//! A world instance: one hub or adventure world with its players and their health, terrain,
//! persisted edits, placed objects, spawned mobs, worn blocks, protected areas and placed
//! cornerstones, the map columns each player holds ([`crate::stream`]), and its store row with the
//! PvP and protection switches as they are now.
//!
//! Instances are created and changed only through [`crate::Registry`], which keeps the invariants
//! that span instances (a session or an account is in one world at a time; one cornerstone per
//! account; one counter of entity ids, [`crate::EntityIds`]). troved reads instances through
//! [`crate::Registry::instance`], for example to send the map columns of [`Instance::column`] and
//! the cells of [`Instance::cell_at`].
//!
//! The block visible at a position is, in order: air outside the world's bounds, a placed
//! cornerstone's edit, a persisted world edit, the generated terrain. A placed object occupies the
//! cell it stands on, which holds air ([`crate::objects`]). Spawned mobs ([`crate::mobs`]) and the
//! wear of damaged blocks ([`crate::wear`]) live in memory only.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::sync::Arc;
use std::time::Instant;

use tracing::{debug, info, trace, warn};
use trove_content::kiwi::Cell;
use trove_store::{
    Aabb, AccountId, AreaId, ObjectId, ProtectedArea, Store, World, WorldId, WorldKind,
};

use crate::attack::{self, AttackReach};
use crate::block::Block;
use trove_content::tables::DamageInfo;

use crate::abilities::{Interaction, Prediction, UseOutcomes};
use crate::block_kinds;
use crate::class::ClassId;
use crate::columns::{
    COLUMN_EDGE, ColumnTerrain, EncodedColumn, PROTECTED_CELL_BIT, block_cell, column_index,
    column_origin, open_cell,
};
use crate::combat::{
    CombatStats, Dice, HitForm, HitKind, PreferredType, RespawnRefusal, SHOT_ORIGIN_SLACK, Strike,
    StrikeOutcome, shot_hits, strike_reaches,
};
use crate::content::WorldContent;
use crate::cooldowns::Cooldowns;
use crate::cornerstone::{CornerstoneGeometry, CornerstoneView, PlacedCornerstone};
use crate::edits::{EditLayer, FlushPolicy};
use crate::energy::{Energy, EnergyStats};
use crate::error::{CornerstoneRejection, EditRejection, RejectReason, WorldError};
use crate::events::{
    BlockChange, EntityId, EntityIds, Outgoing, PlayerView, SessionId, WorldEvent,
};
use crate::geom::{BlockPos, ChunkGeometry, ChunkPos, Position, Rotation};
use crate::guard::{self, BlockPermit, EditTarget, Protection, Rules, VolumePermit};
use crate::inventory::Inventory;
use crate::loot::LootClock;
use crate::mobs::{Act, Brain, Mob, MobAttack, MobSeed, MobView, mob_place, settle};
use crate::motion::{Blocks, Terrain};
use crate::objects::{self, MAX_WORLD_OBJECTS, ObjectSpec, ObjectView};
use crate::progress::Progress;
use crate::provisional;
use crate::registry::{MobsSpawned, ToolHits};
use crate::stats::StatSheet;
use crate::stream::{ColumnViews, MAX_STREAM_RADIUS, StreamSettings};
use crate::terrain::TerrainGenerator;
use crate::wear::{BlockTool, BlockWear};

// docs/abilities-plan.md step 5: the target's side of every hit, and the effects' hits.
mod hits;
pub(crate) use hits::{Dealer, HitPath, Landed, preferred_type};

/// Settings of one instance.
#[derive(Clone, Debug, PartialEq)]
pub struct InstanceConfig {
    /// Geometry of the chunks [`Instance::chunk_blocks`] returns (INFERRED placeholder until S7b).
    pub chunk: ChunkGeometry,
    /// The world's extent: edits outside are refused and nothing is visible there.
    pub bounds: Aabb,
    /// Movement reaches players within this many blocks; `None` reaches the whole instance.
    pub interest_radius: Option<f32>,
    /// Cornerstone shape, or `None` when the world takes no cornerstones.
    pub cornerstones: Option<CornerstoneGeometry>,
    /// When block edits are written.
    pub flush: FlushPolicy,
    /// How far outside the bounds a player may move (see [`provisional::MOVEMENT_MARGIN`]).
    pub movement_margin: f32,
    /// Whether the world keeps, for each player that receives map columns
    /// ([`crate::PlayerSeed::columns`]), which of them it holds, when its terrain is made of map
    /// columns ([`Instance::column_terrain`]): a protection switch then sends each such player
    /// every column it holds again, and so does its join when the switch changed since its entry's
    /// columns went out ([`crate::stream`], docs/refactor.md step 5.3). On by default.
    pub column_views: bool,
    /// With column views, map streaming: the columns past the entry's go to a player as it moves
    /// ([`crate::Registry::columns_due`]). `None`, the default, streams nothing, and every player
    /// then counts as holding every column ([`Instance::has_column`]).
    pub stream: Option<StreamSettings>,
}

impl InstanceConfig {
    /// Defaults for a hub ([`crate::provisional`]).
    pub fn hub() -> Self {
        let (min, max) = provisional::HUB_BOUNDS;
        Self {
            chunk: ChunkGeometry::default(),
            bounds: Aabb::from_corners(min, max),
            interest_radius: Some(provisional::DEFAULT_INTEREST_RADIUS),
            cornerstones: provisional::HUB_ALLOWS_CORNERSTONES.then(CornerstoneGeometry::default),
            flush: FlushPolicy::default(),
            movement_margin: provisional::MOVEMENT_MARGIN,
            column_views: true,
            stream: None,
        }
    }

    /// Defaults for an adventure world ([`crate::provisional`]).
    pub fn adventure() -> Self {
        let (min, max) = provisional::ADVENTURE_BOUNDS;
        Self {
            bounds: Aabb::from_corners(min, max),
            cornerstones: Some(CornerstoneGeometry::default()),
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
}

impl fmt::Debug for InstanceSetup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InstanceSetup")
            .field("config", &self.config)
            .field("generator", &self.generator.profile_id())
            .field("initial_protection", &self.initial_protection)
            .finish()
    }
}

/// A player's health while it is in a world ([`crate::Registry::player_health`]).
///
/// The registry changes it with the hits it works out ([`crate::Registry::strike`] in a PvP world,
/// a mob's swing in [`crate::Registry::tick`]) and with the regeneration of its tick
/// ([`crate::combat`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Health {
    /// Current health, at most `max`.
    pub now: f64,
    /// Its maximum: stat 2 of its stats ([`crate::stats::StatSheet::max_health`]).
    pub max: f64,
    /// When it next comes back; `None` until a hit first schedules it, which counts as due.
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
    pub(crate) position: Position,
    pub(crate) rotation: Rotation,
    pub(crate) health: Health,
    /// Whether it receives map columns ([`crate::PlayerSeed::columns`]).
    pub(crate) columns: bool,
    /// Its death, while it is dead ([`crate::combat`]).
    pub(crate) death: Option<Death>,
    /// Its progress in each class it has any in ([`crate::progress`]); a class without an entry
    /// is at [`Progress::START`].
    pub(crate) progress: BTreeMap<ClassId, Progress>,
    /// What it holds ([`crate::inventory`]).
    pub(crate) inventory: Inventory,
    /// Its stats ([`crate::stats`]).
    pub(crate) stats: StatSheet,
    /// The slot types whose class inventory piece it unbound ([`crate::gear`]).
    pub(crate) unbound: BTreeSet<i64>,
    /// Whether its client is still loading the world: until [`crate::Registry::client_loaded`] no
    /// mob takes it as a target, chases it, swings at it or shoots it (the owner's rule of
    /// 2026-10-27: nobody is hurt before the client has loaded).
    pub(crate) loading: bool,
    /// Its energy ([`crate::energy`]), reached through [`Player::energy`], which regenerates it
    /// first: full at its join (a transfer's too, ours), regenerated at each tick of its
    /// instance, and left as it was at its respawn.
    energy: Energy,
    /// Its cooldowns ([`crate::cooldowns`]): none at its join.
    cooldowns: Cooldowns,
    /// The generator of its predicted shots ([`Prediction`]), seeded with its entity id at its
    /// join, as the authority seeds its own at its first draw (FACT, `FUN_140767360`), and the
    /// client its own (note section 3.7).
    prediction: Prediction,
    /// Its interaction ([`crate::abilities`], docs/abilities-plan.md step 3): none at its join;
    /// a world change and a class switch drop it, and its death ends it.
    interaction: Interaction,
}

impl Player {
    /// Whether mobs may fight it: alive, and its client done loading the world.
    pub(crate) fn in_play(&self) -> bool {
        self.death.is_none() && !self.loading
    }

    /// Its energy brought up to `now` for a check or a set: regenerated while its health is above
    /// 0 (FACT, `FUN_1408c2810`), its clock stopped otherwise ([`crate::energy`]).
    pub(crate) fn energy(&mut self, now: Instant) -> &mut Energy {
        let stats = self.energy_stats();
        let alive = self.health.now > 0.0;
        self.energy.regenerate(now, stats, alive);
        &mut self.energy
    }

    /// The stats its energy follows, stats 3 and 5 of its sheet, which the energy's sets take.
    pub(crate) fn energy_stats(&self) -> EnergyStats {
        EnergyStats::of(&self.stats)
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

/// A dead player's death ([`crate::combat`]): when it died, and whether its respawn is allowed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Death {
    pub(crate) at: Instant,
    pub(crate) allowed: bool,
}

/// A dungeon chest a strike broke: where it stood, its biome and its world's zone level
/// ([`crate::combat::StrikeOutcome::broken_chests`]).
pub type BrokenChest = ([f32; 3], crate::worlds::Biome, u8);

/// What a hit did to a player ([`wound`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wounded {
    /// It lives on.
    Hurt,
    /// It died.
    Killed,
    /// With deaths off, it was knocked out: whole again.
    KnockedOut,
}

/// Takes `amount` of `player`'s health from it at `now` ([`crate::combat`]): its health before and
/// after as the hit shows it, and what the hit did. A hit that would leave it below 1 kills it
/// (its health is 0, its regeneration stops and its death begins), or with `deaths` off knocks it
/// out (the hit shows 1 and it is whole again). Its regeneration starts `regen` after a hit.
fn wound(
    player: &mut Player,
    amount: f64,
    now: Instant,
    deaths: bool,
    regen: std::time::Duration,
) -> (f64, f64, Wounded) {
    let before = player.health.now;
    let after = before - amount;
    if after < 1.0 && !deaths {
        player.health.now = player.health.max;
        return (before, 1.0, Wounded::KnockedOut);
    }
    if after < 1.0 {
        player.health.now = 0.0;
        player.health.regen_at = None;
        player.death = Some(Death {
            at: now,
            allowed: false,
        });
        return (before, 0.0, Wounded::Killed);
    }
    player.health.now = after;
    if player.health.regen_at.is_none_or(|at| at <= now) {
        player.health.regen_at = Some(now + regen);
    }
    (before, after, Wounded::Hurt)
}

/// What follows a [`WorldEvent::PlayerHurt`] of `player` hit from `from` by `killer`, as `wounded`
/// says: its death, or its knockout to `spawn`.
fn after_hurt(
    wounded: Wounded,
    player: &Player,
    killer: EntityId,
    from: [f32; 3],
    spawn: Position,
) -> Option<WorldEvent> {
    match wounded {
        Wounded::Hurt => None,
        Wounded::Killed => Some(WorldEvent::PlayerDied {
            victim: player.entity,
            killer,
            away: away(from, player.position.to_array()),
        }),
        Wounded::KnockedOut => Some(WorldEvent::Knockout {
            victim: player.entity,
            health: player.health.max,
            spawn,
        }),
    }
}

/// `hurt`, then `died` (a death or a knockout) after it, to every player of `sessions`, in session
/// order.
fn tell(sessions: &[SessionId], hurt: WorldEvent, died: Option<WorldEvent>) -> Vec<Outgoing> {
    sessions
        .iter()
        .flat_map(|&to| {
            std::iter::once(Outgoing::new(to, hurt.clone()))
                .chain(died.clone().map(|event| Outgoing::new(to, event)))
        })
        .collect()
}

/// The unit vector on the ground plane from `from` to `to`; +z when they stand on one spot.
fn away(from: [f32; 3], to: [f32; 3]) -> [f32; 3] {
    let (dx, dz) = (to[0] - from[0], to[2] - from[2]);
    let length = (dx * dx + dz * dz).sqrt();
    if length < 1e-4 {
        [0.0, 0.0, 1.0]
    } else {
        [dx / length, 0.0, dz / length]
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
        }
    }
}

/// Who is joining.
#[derive(Clone, Debug)]
pub(crate) struct Arrival {
    pub(crate) account: AccountId,
    pub(crate) name: Option<String>,
    pub(crate) class: ClassId,
    /// The entity id the host chose ([`crate::PlayerSeed::entity`]), else the counter's next.
    pub(crate) entity: Option<EntityId>,
    /// Its health on arrival: full for a join, as it was for a transfer.
    pub(crate) health: Health,
    /// Whether it receives map columns ([`crate::PlayerSeed::columns`]).
    pub(crate) columns: bool,
    /// Its progress in its classes ([`crate::PlayerSeed::progress`]).
    pub(crate) progress: BTreeMap<ClassId, Progress>,
    /// What it holds ([`crate::PlayerSeed::inventory`]).
    pub(crate) inventory: Inventory,
    /// Its stats ([`crate::stats`]): built at a join, kept through a transfer.
    pub(crate) stats: StatSheet,
    /// The slot types whose class inventory piece it unbound ([`crate::gear`]): none at a join,
    /// kept through a transfer.
    pub(crate) unbound: BTreeSet<i64>,
    /// Whether its client is still loading the world ([`crate::PlayerSeed::loading`]).
    pub(crate) loading: bool,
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
}

/// What a stamp would do, checked before anything changes.
#[derive(Debug, Default)]
pub(crate) struct StampCheck {
    /// Permitted writes: the block, and the world's edit there before.
    writes: Vec<(BlockPermit, Block, Option<Block>)>,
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
    /// Permitted writes of the block that was there before.
    restores: Vec<(BlockPermit, Block)>,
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

/// One loaded world.
pub struct Instance {
    world: World,
    config: InstanceConfig,
    generator: Box<dyn TerrainGenerator>,
    content: Arc<WorldContent>,
    areas: Vec<Protection>,
    edits: EditLayer,
    cornerstones: BTreeMap<AccountId, PlacedCornerstone>,
    /// Placed objects, by id, each with the entity id it is shown with once it was shown
    /// ([`ObjectView::entity`]), and the cell each occupies.
    objects: BTreeMap<ObjectId, ObjectView>,
    object_cells: HashMap<BlockPos, ObjectId>,
    players: BTreeMap<SessionId, Player>,
    /// Unordered pairs (smaller session first) of players within the interest radius.
    in_range: BTreeSet<(SessionId, SessionId)>,
    /// The registry's entity ids.
    ids: EntityIds,
    /// Spawned mobs, in spawn order, the dead ones not yet gone among them ([`crate::mobs`]).
    mobs: Vec<Mob>,
    /// The shooting mobs' bullets in flight (crate::mobs).
    bullets: Vec<Bullet>,
    /// The damaged blocks ([`crate::wear`]).
    wear: BlockWear,
    /// Which map columns each player holds, and the entries sent before a join
    /// ([`crate::stream`]).
    views: ColumnViews,
    /// The loot cubes in flight and the players' notices due ([`crate::loot`]).
    loot: LootClock,
    /// The players' allies ([`crate::allies`]).
    allies: crate::allies::Allies,
    /// The woken dungeons ([`crate::dungeon_runs`]).
    runs: crate::dungeon_runs::Runs,
    /// What each account has seen of the world while it is loaded, in an adventure world
    /// ([`crate::explored`]).
    explored: BTreeMap<AccountId, crate::explored::Explored>,
    /// The residents of its open ground ([`crate::spawner`]).
    spawner: crate::spawner::Spawner,
    /// What its players' interactions recorded for step 9 to run, a summon's release and a cast
    /// ([`crate::abilities`]; docs/abilities-plan.md step 3).
    use_outcomes: UseOutcomes,
    /// The effects its players, mobs and ability entities hold ([`crate::effects`]).
    effects: crate::effects::EffectStore,
    // docs/abilities-plan.md step 5 (`hits`).
    /// The dice of the engine's hits, an effect's, a bullet's and an explosion's, and of the
    /// finder's random sort (ours: one per instance, seeded as the registry's; [`crate::combat`]).
    engine_dice: Dice,
    /// Whether a hit that takes a player to 0 kills it, else knocks it out: the registry's switch
    /// ([`crate::Registry::set_player_death`]), which it sets on every instance it holds and on
    /// each it opens ([`Instance::set_deaths`]), for every hit on a player.
    deaths: bool,
    /// Its players' bullets and the ability entities in it ([`crate::ability_entities`],
    /// docs/abilities-plan.md step 6).
    ability_entities: crate::ability_entities::AbilityEntities,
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
            .field("cornerstones", &self.cornerstones.len())
            .field("objects", &self.objects.len())
            .field("players", &self.players.len())
            .field("mobs", &self.mobs.len())
            .finish_non_exhaustive()
    }
}

fn pair(a: SessionId, b: SessionId) -> (SessionId, SessionId) {
    if a <= b { (a, b) } else { (b, a) }
}

impl Instance {
    /// The world with its terrain settings recorded as the generator's (`profile_id`), when they
    /// differ from those stored. A change of the generator (a new ground version, other dungeon
    /// kits, a regenerated seed) is expected; it matters only to what is stored on the ground, so
    /// troved warns when the world holds block edits or placed objects, which now stand on other
    /// terrain, and says so once: the new settings are stored, so the next load is quiet.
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
        if !matches!(world.kind, WorldKind::Hub | WorldKind::Adventure) {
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
        for object in store.objects().list(world.id)? {
            let view = ObjectView::from(object);
            object_cells.insert(view.cell, view.id);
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
        let views = ColumnViews::new(config.stream);
        let spawner =
            crate::spawner::Spawner::with_buried(store.worlds().dead_residents(world.id)?);
        let allies = crate::allies::Allies::new(content.data.tuning().allies);
        Ok(Self {
            world,
            config,
            generator,
            content,
            areas,
            edits,
            cornerstones: BTreeMap::new(),
            objects,
            object_cells,
            players: BTreeMap::new(),
            in_range: BTreeSet::new(),
            ids,
            mobs: Vec::new(),
            bullets: Vec::new(),
            wear: BlockWear::default(),
            views,
            loot: LootClock::default(),
            allies,
            runs: crate::dungeon_runs::Runs::default(),
            explored: BTreeMap::new(),
            spawner,
            use_outcomes: UseOutcomes::default(),
            effects: crate::effects::EffectStore::new(),
            engine_dice: Dice::default(),
            deaths: true,
            ability_entities: crate::ability_entities::AbilityEntities::default(),
        })
    }

    // ----- reads -----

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

    /// The instance's settings.
    pub fn config(&self) -> &InstanceConfig {
        &self.config
    }

    /// Where players appear.
    pub fn spawn(&self) -> Position {
        self.generator.spawn()
    }

    /// The block visible at `pos` (see the module notes).
    pub fn block_at(&self, pos: BlockPos) -> Block {
        if !pos.is_in(&self.config.bounds) {
            return Block::Air;
        }
        if let Some(block) = self
            .cornerstones
            .values()
            .find_map(|cornerstone| cornerstone.get(pos))
        {
            return block;
        }
        self.world_block_at(pos)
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
        self.edits
            .get(pos)
            .unwrap_or_else(|| self.generator.block_at(pos))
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
        self.players
            .iter()
            .map(|(&session, player)| (session, player.view()))
    }

    /// A player present, by session.
    pub fn player(&self, session: SessionId) -> Option<PlayerView> {
        self.players.get(&session).map(Player::view)
    }

    /// Number of players present.
    pub fn player_count(&self) -> usize {
        self.players.len()
    }

    /// Whether the account is present.
    pub fn has_account(&self, account: AccountId) -> bool {
        self.players
            .values()
            .any(|player| player.account == account)
    }

    /// The placed cornerstones, by owner.
    pub fn cornerstones(&self) -> impl Iterator<Item = CornerstoneView> + '_ {
        self.cornerstones.values().map(PlacedCornerstone::view)
    }

    /// The cornerstone of `owner`, if placed here.
    pub fn cornerstone(&self, owner: AccountId) -> Option<CornerstoneView> {
        self.cornerstones.get(&owner).map(PlacedCornerstone::view)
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

    /// Number of placed objects.
    pub fn object_count(&self) -> usize {
        self.objects.len()
    }

    /// The spawned mobs as they were born, in spawn order; a dead one counts until it goes
    /// (tuning.yaml's `combat.remove_after_death_ms`).
    pub fn mobs(&self) -> impl Iterator<Item = &MobView> + '_ {
        self.mobs.iter().map(|mob| &mob.view)
    }

    /// The spawned mob `entity`, as it was born.
    pub fn mob(&self, entity: EntityId) -> Option<&MobView> {
        self.mobs().find(|view| view.entity == entity)
    }

    /// Number of spawned mobs, a dead one counting until it goes.
    pub fn mob_count(&self) -> usize {
        self.mobs.len()
    }

    /// The damage the block at `pos` has taken from the block tool and still bears (0 when it is
    /// not worn; [`crate::wear`]).
    pub fn block_wear(&self, pos: BlockPos) -> u32 {
        self.wear.damage(pos)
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

    /// Whether the block visible at `pos` is the generated terrain's: no world edit and no
    /// cornerstone edit holds it.
    pub fn is_generated(&self, pos: BlockPos) -> bool {
        self.edits.get(pos).is_none()
            && self
                .cornerstones
                .values()
                .all(|cornerstone| cornerstone.get(pos).is_none())
    }

    /// The world's terrain as map columns, when it is made of them ([`ColumnTerrain`]: the hub
    /// with a world entry's columns).
    pub fn column_terrain(&self) -> Option<&ColumnTerrain> {
        self.generator.columns()
    }

    /// The cell the client is shown at `pos`. Where the world shows its generated terrain and the
    /// terrain is made of map columns, that is the columns' own cell ([`ColumnTerrain::cell_at`]),
    /// opened when `open` (the open variant of the protection switch, [`open_cell`]); elsewhere the
    /// cell of the block the world holds there ([`block_cell`]), air outside the world's bounds.
    /// `None` for a block without a material. A column the world sends ([`Instance::column`])
    /// holds the same cells.
    pub fn cell_at(&self, pos: BlockPos, open: bool) -> Option<Cell> {
        if self.is_generated(pos)
            && let Some(cell) = self
                .generator
                .columns()
                .and_then(|terrain| terrain.cell_at(pos))
        {
            return Some(if open { open_cell(cell) } else { cell });
        }
        block_cell(&self.content.blocks, self.block_at(pos))
    }

    /// The world's blocks as its players are shown them, in the variant its protection switch puts
    /// in force ([`Instance::cell_at`]): what a body moving here collides with ([`crate::motion`]).
    pub fn blocks(&self) -> Blocks<'_> {
        Blocks {
            instance: self,
            open: !self.world.protection,
        }
    }

    /// The map column at `origin` (a multiple of 16 on both axes) as the client is sent it now:
    /// the terrain's column opened when `open` ([`ColumnTerrain::encode_column`]), with the cell
    /// of every position inside it that a world edit or a cornerstone holds baked in, as
    /// [`Instance::cell_at`] gives it. A placed object stands on air, so its cell is air. `None`
    /// when the world's terrain is not made of map columns.
    pub fn column(
        &self,
        origin: [i32; 2],
        open: bool,
    ) -> Option<Result<EncodedColumn, WorldError>> {
        let terrain = self.generator.columns()?;
        Some(terrain.encode_column(origin, open, &self.baked_cells(origin)))
    }

    /// The cells of the positions inside the column at `origin` that the world's edits or a
    /// cornerstone hold, by column index ([`column_index`]), in index order.
    fn baked_cells(&self, origin: [i32; 2]) -> Vec<(u32, Cell)> {
        let index_of = |pos: BlockPos| -> Option<u32> {
            let [x, y, z] = pos.to_i64();
            column_index(
                usize::try_from(x - i64::from(origin[0])).ok()?,
                usize::try_from(y).ok()?,
                usize::try_from(z - i64::from(origin[1])).ok()?,
            )
        };
        let edge = i64::from(COLUMN_EDGE);
        let [ox, oz] = origin.map(i64::from);
        let crosses = |volume: &Aabb| {
            let ([x0, _, z0], [x1, _, z1]) =
                (volume.min().map(i64::from), volume.max().map(i64::from));
            x0 < ox + edge && x1 >= ox && z0 < oz + edge && z1 >= oz
        };
        let cornerstones = self
            .cornerstones
            .values()
            .filter(|cornerstone| crosses(&cornerstone.volume()))
            .flat_map(|cornerstone| cornerstone.blocks().map(|(pos, _)| pos));
        let mut cells = BTreeMap::new();
        for pos in self
            .edits
            .positions_in_column(origin)
            .into_iter()
            .chain(cornerstones)
        {
            let Some(index) = index_of(pos) else {
                continue;
            };
            if let Some(cell) = block_cell(&self.content.blocks, self.block_at(pos)) {
                cells.insert(index, cell);
            }
        }
        cells.into_iter().collect()
    }

    /// Whether the player of `session` holds the map column of `cell` ([`crate::stream`]): with
    /// map streaming, a column its entry or streaming sent it that has not left its circle since;
    /// always where the world streams no columns, and for a player that receives none
    /// ([`crate::PlayerSeed::columns`]). Placed objects reach the players that hold their column.
    pub fn has_column(&self, session: SessionId, cell: BlockPos) -> bool {
        !self.keeps_views() || self.views.holds(session, column_origin(cell.x, cell.z))
    }

    /// Whether the world keeps which columns its players hold: its terrain is made of map columns
    /// and its settings say so ([`InstanceConfig::column_views`]).
    fn keeps_views(&self) -> bool {
        self.config.column_views && self.generator.columns().is_some()
    }

    /// Whether the open variant of the map columns is in force: the protection switch is off.
    fn is_open(&self) -> bool {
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

    /// The map column the player of `session` stands in; `[0, 0]` for one not here.
    fn column_of(&self, session: SessionId) -> [i32; 2] {
        self.players
            .get(&session)
            .and_then(|player| player.position.block())
            .map_or([0, 0], |block| column_origin(block.x, block.z))
    }

    /// Number of edit cells waiting to be written.
    pub fn unsaved_cells(&self) -> usize {
        self.edits.dirty_cells()
    }

    fn rules(&self) -> Rules<'_> {
        Rules {
            bounds: &self.config.bounds,
            areas: &self.areas,
            cornerstones: &self.cornerstones,
        }
    }

    fn within_radius(&self, a: Position, b: Position) -> bool {
        match self.config.interest_radius {
            None => true,
            Some(radius) => a.distance_squared(b) <= f64::from(radius) * f64::from(radius),
        }
    }

    pub(crate) fn to_all(&self, event: &WorldEvent) -> Vec<Outgoing> {
        self.players
            .keys()
            .map(|&to| Outgoing::new(to, event.clone()))
            .collect()
    }

    fn to_others(&self, except: SessionId, event: &WorldEvent) -> Vec<Outgoing> {
        self.players
            .keys()
            .filter(|&&to| to != except)
            .map(|&to| Outgoing::new(to, event.clone()))
            .collect()
    }

    fn account_of(&self, session: SessionId) -> Result<AccountId, WorldError> {
        self.players
            .get(&session)
            .map(|player| player.account)
            .ok_or(WorldError::UnknownSession(session))
    }

    pub(crate) fn player_state(&self, session: SessionId) -> Option<&Player> {
        self.players.get(&session)
    }

    /// The player of `session`, to change.
    pub(crate) fn player_mut(&mut self, session: SessionId) -> Option<&mut Player> {
        self.players.get_mut(&session)
    }

    /// The sessions of the players present, in session order.
    pub(crate) fn sessions(&self) -> impl Iterator<Item = SessionId> + '_ {
        self.players.keys().copied()
    }

    /// The shared content tables.
    pub(crate) fn content(&self) -> &Arc<WorldContent> {
        &self.content
    }

    /// What its players' interactions recorded for step 9 to run
    /// ([`crate::abilities::UseOutcomes`]).
    pub(crate) fn use_outcomes(&mut self) -> &mut UseOutcomes {
        &mut self.use_outcomes
    }

    /// The parts the effects change, borrowed apart ([`crate::effects`]).
    pub(crate) fn effect_parts(&mut self) -> crate::effects::Parts<'_> {
        crate::effects::Parts {
            store: &mut self.effects,
            players: &mut self.players,
            mobs: &mut self.mobs,
            content: &self.content,
            ids: &self.ids,
        }
    }

    /// The parts the effects read ([`crate::effects`]).
    pub(crate) fn effect_view(&self) -> crate::effects::View<'_> {
        crate::effects::View {
            store: &self.effects,
            players: &self.players,
            mobs: &self.mobs,
            content: &self.content,
        }
    }

    /// The registry's entity ids.
    pub(crate) fn ids(&self) -> &EntityIds {
        &self.ids
    }

    /// The loot cubes in flight and the notices due ([`crate::loot`]).
    pub(crate) fn allies_mut(&mut self) -> &mut crate::allies::Allies {
        &mut self.allies
    }

    pub(crate) fn allies(&self) -> &crate::allies::Allies {
        &self.allies
    }

    pub(crate) fn loot_waiting(&self) -> impl Iterator<Item = &crate::loot::LootCube> {
        self.loot.waiting()
    }

    pub(crate) fn loot_clock(&mut self) -> &mut LootClock {
        &mut self.loot
    }

    // ----- switches -----

    /// Puts the PvP switch the store holds now in force.
    pub(crate) fn set_pvp(&mut self, on: bool) {
        self.world.pvp = on;
    }

    /// Puts the protection switch the store holds now in force; returns whether it changed.
    pub(crate) fn set_protection(&mut self, on: bool) -> bool {
        std::mem::replace(&mut self.world.protection, on) != on
    }

    // ----- presence -----

    /// The checks [`Instance::join`] makes, without joining: when they pass, a join of this
    /// session and account succeeds as long as the instance does not change in between.
    pub(crate) fn check_admission(
        &self,
        session: SessionId,
        account: AccountId,
    ) -> Result<(), WorldError> {
        let world = self.world.id;
        if self.players.contains_key(&session) {
            return Err(WorldError::SessionInUse { session, world });
        }
        if self.has_account(account) {
            return Err(WorldError::AccountOnline { account, world });
        }
        if self.ids.exhausted() {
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
            // A host-chosen id: never 0 (P1 ignores entity 0), never one a present player holds,
            // and the registry's own ids continue above it, so the two sources cannot collide.
            Some(entity) => {
                if entity.0 < provisional::FIRST_ENTITY_ID
                    || self.players.values().any(|player| player.entity == entity)
                {
                    return Err(WorldError::EntityInUse { world, entity });
                }
                self.ids.skip_past(entity);
                entity
            }
            None => self
                .ids
                .try_next()
                .ok_or(WorldError::EntityIdsExhausted(world))?,
        };

        // Its effects stayed in the world it left (crate::effects).
        let (stats, health) = crate::effects::without_effects(arrival.stats, arrival.health);
        let energy = Energy::full(EnergyStats::of(&stats));
        let player = Player {
            entity,
            account: arrival.account,
            name: arrival.name,
            class: arrival.class,
            position: self.generator.spawn(),
            rotation: Rotation::default(),
            health,
            columns: arrival.columns,
            death: None,
            progress: arrival.progress,
            inventory: arrival.inventory,
            stats,
            unbound: arrival.unbound,
            loading: arrival.loading,
            energy,
            cooldowns: Cooldowns::new(),
            prediction: Prediction::new(entity.0),
            interaction: Interaction::default(),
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
            self.players
                .values()
                .map(|other| Outgoing::new(session, WorldEvent::PlayerSpawned(other.view()))),
        );
        events.extend(self.cornerstones.values().map(|cornerstone| {
            Outgoing::new(
                session,
                WorldEvent::CornerstonePlaced {
                    owner: cornerstone.owner(),
                    volume: cornerstone.volume(),
                },
            )
        }));
        // The effects the players present hold, to the newcomer alone (crate::effects::show).
        events.extend(self.shown_player_effects(session));
        // The placed objects follow the join (`Instance::show_objects`), once the host has sent
        // what a switch during the entry sends again (`crate::stream`).
        events.extend(self.to_all(&WorldEvent::PlayerSpawned(player.view())));
        let near: Vec<SessionId> = self
            .players
            .iter()
            .filter(|(_, other)| self.within_radius(player.position, other.position))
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
        let (account, at) = (player.account, player.position.to_array());
        self.players.insert(session, player);
        events.extend(self.explore(session, account, at, true));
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
        let player = self.players.remove(&session)?;
        self.drop_effects_of(player.entity);
        self.in_range.retain(|&(a, b)| a != session && b != session);
        self.views.close(session);
        // Its bullets and ability entities go with it (crate::ability_entities).
        let mut events = self.drop_ability_entities_of(player.entity);
        if let Some(gone) = self.allies.remove(session, Instant::now()) {
            events.extend(self.to_all(&gone));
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

    pub(crate) fn move_player(
        &mut self,
        session: SessionId,
        position: Position,
        rotation: Rotation,
    ) -> Result<Vec<Outgoing>, WorldError> {
        let world = self.world.id;
        let valid = position.is_finite()
            && rotation.is_finite()
            && position.is_near(&self.config.bounds, self.config.movement_margin);
        let mover = self
            .players
            .get_mut(&session)
            .ok_or(WorldError::UnknownSession(session))?;
        if !valid {
            return Err(WorldError::InvalidPosition(world));
        }
        mover.position = position;
        mover.rotation = rotation;
        let entity = mover.entity;
        let account = mover.account;
        let moved = WorldEvent::PlayerMoved {
            entity,
            position,
            rotation,
        };
        let mut events = Vec::new();
        let others: Vec<(SessionId, WorldEvent, Position)> = self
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
        events.extend(self.explore(session, account, position.to_array(), false));
        trace!(world = %self.world.id, session = %session, "player moved");
        Ok(events)
    }

    /// The cells of an adventure world the player of `session` sees at `at` ([`crate::explored`]):
    /// the regions that changed for it, or at its `entry` every region it has seen.
    fn explore(
        &mut self,
        session: SessionId,
        account: AccountId,
        at: [f32; 3],
        entry: bool,
    ) -> Option<Outgoing> {
        self.adventure_ground()?;
        let seen = self.explored.entry(account).or_default();
        let changed = seen.reveal(at);
        let regions = if entry { seen.regions() } else { changed };
        (!regions.is_empty()).then(|| Outgoing::new(session, WorldEvent::Explored { regions }))
    }

    pub(crate) fn set_class(
        &mut self,
        session: SessionId,
        class: ClassId,
    ) -> Result<Vec<Outgoing>, WorldError> {
        let player = self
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

    // ----- blocks -----

    pub(crate) fn edit(
        &mut self,
        session: SessionId,
        pos: BlockPos,
        block: Block,
    ) -> Result<EditApplied, WorldError> {
        let editor = self.account_of(session)?;
        let current = self.block_at(pos);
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
        let permit = guard::authorize_block(&self.rules(), editor, pos).map_err(reject)?;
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
        let applied = match target {
            EditTarget::World => self.edits.apply(&permit, block),
            EditTarget::Cornerstone(owner) => self
                .cornerstones
                .get_mut(&owner)
                .is_some_and(|cornerstone| cornerstone.set(&permit, block)),
        };
        if !applied {
            // Unreachable: the permit was issued against the current state.
            warn!(world = %self.world.id, %pos, "authorised edit was not recorded");
            return Ok(EditApplied {
                change: None,
                target,
                events: Vec::new(),
            });
        }
        let change = BlockChange { pos, block };
        debug!(world = %self.world.id, session = %session, %pos, %block, ?target, "block edited");
        Ok(EditApplied {
            change: Some(change),
            target,
            events: self.to_others(session, &WorldEvent::BlocksChanged(vec![change])),
        })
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
                Ok(permit) => check.writes.push((permit, block, self.edits.get(pos))),
            }
        }
        check
    }

    /// Carries a checked stamp out: the world's edits take its blocks (written by the next
    /// flush), and every player present learns of them. Returns what changed, for taking it back.
    pub(crate) fn apply_stamp(&mut self, check: StampCheck) -> (Vec<StampedCell>, Vec<Outgoing>) {
        let mut stamped = Vec::with_capacity(check.writes.len());
        for (permit, block, before) in check.writes {
            if self.edits.apply(&permit, block) {
                stamped.push(StampedCell {
                    pos: permit.pos(),
                    placed: block,
                    before,
                });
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
        let events = if changes.is_empty() {
            Vec::new()
        } else {
            self.to_all(&WorldEvent::BlocksChanged(changes))
        };
        (stamped, events)
    }

    /// Checks taking back the stamp that changed `cells`: a position that still holds what the
    /// stamp placed gets its earlier edit back (through [`guard::authorize_stamp`]), or loses its
    /// edit where the generated terrain showed before; any other position was edited since and is
    /// kept. Nothing changes.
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
                        Ok(permit) => check.restores.push((permit, block)),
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
                    changes.push(BlockChange { pos, block });
                }
            }
        }
        for (permit, block) in check.restores {
            let pos = permit.pos();
            let old = self.block_at(pos);
            if self.edits.apply(&permit, block) {
                restored += 1;
                if block != old {
                    changes.push(BlockChange { pos, block });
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
        changes.sort_unstable_by_key(|change| change.pos);
        let events = if changes.is_empty() {
            Vec::new()
        } else {
            self.to_all(&WorldEvent::BlocksChanged(changes))
        };
        (restored, events)
    }

    /// Discards every world edit (after the store did) and reverts the blocks for everyone.
    pub(crate) fn reset_edits(&mut self) -> Vec<Outgoing> {
        let positions = self.edits.positions();
        let before: Vec<Block> = positions.iter().map(|&pos| self.block_at(pos)).collect();
        self.edits.clear();
        let changes: Vec<BlockChange> = positions
            .into_iter()
            .zip(before)
            .filter_map(|(pos, old)| {
                let block = self.block_at(pos);
                (block != old).then_some(BlockChange { pos, block })
            })
            .collect();
        info!(world = %self.world.id, reverted = changes.len(), "world edits reset");
        if changes.is_empty() {
            Vec::new()
        } else {
            self.to_all(&WorldEvent::BlocksChanged(changes))
        }
    }

    // ----- placed objects -----

    /// Checks that `editor` (`None` for the server) may place `spec` (crate::objects): a path and
    /// rotation that can be stored, the guard's checks, a cell that holds air and no object (nor
    /// one of `taken`, the cells of a batch before it), and room for another object besides
    /// `taken`.
    pub(crate) fn check_object_site(
        &self,
        editor: Option<AccountId>,
        spec: &ObjectSpec,
        taken: &HashSet<BlockPos>,
    ) -> Result<(), RejectReason> {
        objects::check_object(&spec.path, spec.rotation)?;
        guard::authorize_object(&self.rules(), editor, spec.cell)?;
        if self.object_cells.contains_key(&spec.cell)
            || taken.contains(&spec.cell)
            || !self.block_at(spec.cell).is_air()
        {
            return Err(RejectReason::Occupied);
        }
        if self.objects.len() + taken.len() >= MAX_WORLD_OBJECTS {
            return Err(RejectReason::TooManyObjects);
        }
        Ok(())
    }

    /// Checks that `editor` may take the object at `pos` away: one stands there, it is the
    /// editor's own, and the guard lets the editor change the cell. Returns its id.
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

    /// The refusal of an object operation at `pos`, with the block there.
    pub(crate) fn object_rejection(&self, pos: BlockPos, reason: RejectReason) -> WorldError {
        WorldError::EditRejected(EditRejection {
            pos,
            reason,
            current: self.block_at(pos),
        })
    }

    /// Shows a placed object (stored already) to every player present that holds its column
    /// ([`Instance::has_column`]), its entity id drawn now when one does ([`ObjectView::entity`]);
    /// the others are shown it when its column reaches them. Returns the object as it stands.
    pub(crate) fn add_object(&mut self, mut object: ObjectView) -> (ObjectView, Vec<Outgoing>) {
        debug!(world = %self.world.id, object = %object.id, cell = %object.cell, "object placed");
        self.object_cells.insert(object.cell, object.id);
        let shown: Vec<SessionId> = self
            .players
            .keys()
            .copied()
            .filter(|&session| self.has_column(session, object.cell))
            .collect();
        if !shown.is_empty() && object.entity.is_none() {
            object.entity = Some(self.ids.next());
        }
        let events = shown
            .into_iter()
            .map(|to| Outgoing::new(to, WorldEvent::ObjectPlaced(object.clone())))
            .collect();
        self.objects.insert(object.id, object.clone());
        (object, events)
    }

    /// The entity id the placed object `id` is shown with: the one drawn when a player was first
    /// shown it, else drawn from the registry's ids now, then the same while the object stands.
    /// `None` when no such object stands here.
    pub(crate) fn object_entity(&mut self, id: ObjectId) -> Option<EntityId> {
        let ids = &self.ids;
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
        let ids = &self.ids;
        self.objects
            .values_mut()
            .filter(|object| pick(object))
            .map(|object| {
                object.entity.get_or_insert_with(|| ids.next());
                Outgoing::new(session, WorldEvent::ObjectPlaced(object.clone()))
            })
            .collect()
    }

    /// Takes a placed object (removed from the store already) away for everyone present, with
    /// the entity id it was shown with, if it was.
    pub(crate) fn take_object(&mut self, id: ObjectId) -> Option<(ObjectView, Vec<Outgoing>)> {
        let object = self.objects.remove(&id)?;
        self.object_cells.remove(&object.cell);
        let entity = object.entity;
        debug!(world = %self.world.id, object = %id, "object removed");
        let events = self.to_all(&WorldEvent::ObjectRemoved {
            id,
            cell: object.cell,
            entity,
        });
        Some((object, events))
    }

    /// Takes every placed object away (after the store discarded them) for everyone present.
    pub(crate) fn clear_objects(&mut self) -> Vec<Outgoing> {
        let ids: Vec<ObjectId> = self.objects.keys().copied().collect();
        ids.into_iter()
            .filter_map(|id| self.take_object(id))
            .flat_map(|(_, events)| events)
            .collect()
    }

    /// The placed objects the player of `session` is shown when it enters, after its join
    /// ([`crate::Registry::show_objects`]): those in the columns it holds.
    pub(crate) fn show_objects(&mut self, session: SessionId) -> Vec<Outgoing> {
        let held: HashSet<ObjectId> = self
            .objects
            .values()
            .filter(|object| self.has_column(session, object.cell))
            .map(|object| object.id)
            .collect();
        self.show_objects_where(session, |object| held.contains(&object.id))
    }

    // ----- map columns (crate::stream) -----

    /// Records that `entity`'s player was sent the entry's columns in the variant `sent` names, or
    /// without it in the variant in force ([`crate::Registry::entry_columns`]). Returns that
    /// variant (whether open), and the session of a player present who must get its columns
    /// again: one that joined already and was sent the other variant, whose re-send is queued now.
    /// `None` where the world keeps no column views.
    pub(crate) fn entry_columns(
        &mut self,
        entity: EntityId,
        sent: Option<bool>,
    ) -> Option<(bool, Option<SessionId>)> {
        if !self.keeps_views() {
            return None;
        }
        let open = sent.unwrap_or(self.is_open());
        let joined = self
            .players
            .iter()
            .find(|(_, player)| player.entity == entity)
            .map(|(&session, _)| session);
        let Some(session) = joined else {
            self.views.record(entity, open);
            return Some((open, None));
        };
        let stale = open != self.is_open() && self.views.has_view(session);
        if stale {
            let here = self.column_of(session);
            self.views.queue_resend(session, here);
        }
        Some((open, stale.then_some(session)))
    }

    /// Queues every column each player holds to go to it again (a protection switch changed what
    /// is in force), the nearest first. Returns the players queued, in session order: those with
    /// a view.
    pub(crate) fn queue_resends(&mut self) -> Vec<SessionId> {
        if !self.keeps_views() {
            return Vec::new();
        }
        let sessions: Vec<SessionId> = self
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
    /// them, after the player forgot the columns that left its circle ([`crate::stream`]).
    pub(crate) fn columns_due(&mut self, session: SessionId, budget: usize) -> Vec<Outgoing> {
        if !self.keeps_views() || !self.views.streams() {
            return Vec::new();
        }
        let Some(block) = self
            .players
            .get(&session)
            .and_then(|player| player.position.block())
        else {
            return Vec::new();
        };
        let here = column_origin(block.x, block.z);
        let due = self
            .views
            .columns_due(session, here, &self.config.bounds, budget);
        self.columns_shown(session, due)
    }

    /// [`WorldEvent::ColumnsDue`] of `origins` for the player of `session`, in the variant in
    /// force, then the placed objects in them; nothing for no origins.
    fn columns_shown(&mut self, session: SessionId, origins: Vec<[i32; 2]>) -> Vec<Outgoing> {
        if origins.is_empty() {
            return Vec::new();
        }
        let due: HashSet<[i32; 2]> = origins.iter().copied().collect();
        let mut events = vec![Outgoing::new(
            session,
            WorldEvent::ColumnsDue {
                origins,
                open: self.is_open(),
            },
        )];
        events.extend(self.show_objects_where(session, |object| {
            due.contains(&column_origin(object.cell.x, object.cell.z))
        }));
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
        let buried = self.write_dead(store);
        let written = self
            .edits
            .flush(store, self.world.id, &self.content.blocks)?;
        buried.map(|()| written)
    }

    /// Writes the block edits once they are due, and the residents killed since the last
    /// write (rare: one at most each kill, at troved's timer of about a second).
    pub(crate) fn flush_due(
        &mut self,
        store: &mut Store,
        now: Instant,
    ) -> Result<usize, WorldError> {
        let buried = self.write_dead(store);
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

    // ----- spawned mobs (crate::mobs) -----

    /// Brings `count` mobs of `seed` into being beside the player of `session`: at most one per
    /// offset of tuning.yaml's `admin_spawn`, each on its block centre ([`mob_place`]) facing the
    /// player, with an entity id and the next one for its ability, and shown to every player
    /// present. Refused, drawing no id, when the world would keep more than its `world.max_mobs`.
    pub(crate) fn spawn_mobs(
        &mut self,
        session: SessionId,
        seed: &MobSeed,
        count: usize,
        now: Instant,
    ) -> Result<MobsSpawned, WorldError> {
        let at = self
            .players
            .get(&session)
            .map(|player| player.position)
            .ok_or(WorldError::UnknownSession(session))?;
        let held = self.mobs.len();
        let data = Arc::clone(&self.content.data);
        let offsets = &data.tuning().admin_spawn.offsets;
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
            born.push(self.born(seed, position, home, yaw, now));
        }
        let told: Vec<SessionId> = self.players.keys().copied().collect();
        let events = born
            .iter()
            .flat_map(|view| self.to_all(&WorldEvent::MobSpawned(view.clone())))
            .collect();
        debug!(world = %self.world.id, kind = %seed.kind, mobs = born.len(), "mobs spawned");
        Ok(MobsSpawned {
            world: self.world.id,
            mobs: born,
            told,
            events,
        })
    }

    /// A mob of `seed` born at `position` on its home block `home`, facing `yaw`: set on the ground
    /// under its spot, out of any block it would stand in, with an entity id and the next one for
    /// its ability, as the official server numbered them; kept, not yet shown.
    fn born(
        &mut self,
        seed: &MobSeed,
        position: [f32; 3],
        mut home: [i32; 3],
        yaw: f32,
        now: Instant,
    ) -> MobView {
        let entity = self.ids.next();
        let ability = self.ids.next();
        let mut slots: Vec<(u8, EntityId)> = Vec::new();
        for mv in &seed.moves {
            if mv.slot != 0 && !slots.iter().any(|(slot, _)| *slot == mv.slot) {
                slots.push((mv.slot, self.ids.next()));
            }
        }
        slots.sort_unstable_by_key(|(slot, _)| *slot);
        let position = settle(position, seed.bounds, &seed.ai, &self.blocks());
        #[allow(clippy::cast_possible_truncation)]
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
            max_health: seed.max_health,
            slots,
        };
        self.mobs.push(Mob {
            view: view.clone(),
            brain: Brain::new(entity, position, yaw, seed, now),
            stats: seed.stats,
            swing: seed.swing,
            remove_at: None,
            sheet: crate::mobs::sheet::MobSheet::new(&seed.ai),
            tags: seed.tags.clone(),
        });
        view
    }

    // ----- dungeons (crate::dungeon_runs) -----

    /// The adventure ground the world's terrain is made of, if it is.
    #[must_use]
    pub fn adventure_ground(&self) -> Option<Arc<crate::AdventureGround>> {
        self.column_terrain()
            .and_then(ColumnTerrain::set)
            .and_then(|set| set.adventure_ground())
            .cloned()
    }

    /// The dungeons' part of the tick ([`crate::dungeon_runs`]): those players come near wake,
    /// those whose boss died are cleared, those nobody is near sleep. Every player present is
    /// told what appears and goes.
    fn tick_dungeons(&mut self, now: Instant) -> Vec<Outgoing> {
        let tuning = self.content.data.tuning().dungeons;
        let mut events = self.activate_due(now);
        events.extend(self.remove_broken(now));
        if self.runs.next_check.is_some_and(|next| now < next) {
            return events;
        }
        self.runs.next_check = Some(now + tuning.check);
        let Some(ground) = self.adventure_ground() else {
            self.runs.fallen.clear();
            return events;
        };
        let near: Vec<[f32; 3]> = self
            .players
            .values()
            .filter(|player| player.death.is_none())
            .map(|player| player.position.to_array())
            .collect();
        // Woken by a player near.
        for at in &near {
            #[allow(clippy::cast_possible_truncation)]
            let (x, z) = (at[0].floor() as i32, at[2].floor() as i32);
            for dungeon in ground.dungeons_covering(x, z, tuning.wake_reach) {
                if !self.runs.runs.contains_key(&dungeon.origin) {
                    events.extend(self.wake(&ground, dungeon, now));
                }
            }
        }
        // Cleared by its boss's death; asleep when nobody came near for long enough.
        let origins: Vec<[i32; 3]> = self.runs.runs.keys().copied().collect();
        for &origin in &origins {
            events.extend(self.clear_if_won(origin, now));
        }
        self.runs.fallen.clear();
        for origin in origins {
            let Some(run) = self.runs.runs.get_mut(&origin) else {
                continue;
            };
            #[allow(clippy::cast_possible_truncation)]
            let watched = near.iter().any(|at| {
                run.dungeon.covers(
                    at[0].floor() as i32,
                    at[2].floor() as i32,
                    tuning.wake_reach,
                )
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

    /// Wakes `dungeon`: its boss (unless it was cleared), elites and mobs come into being.
    fn wake(
        &mut self,
        ground: &crate::AdventureGround,
        dungeon: Arc<crate::dungeons::PlacedDungeon>,
        now: Instant,
    ) -> Vec<Outgoing> {
        use crate::dungeon_runs::{Roster, Run, stand};
        use crate::mobs::MobRank;
        let origin = dungeon.origin;
        let biome = ground
            .zone_at(origin[0], origin[2])
            .map_or(crate::worlds::Biome::Highlands, |zone| {
                ground.recipe().zones[zone].biome
            });
        let level = ground.world().tier.get();
        let kinds = self.content.data.biome(biome);
        let roster = Roster::of(&dungeon, &self.content.data.tuning().dungeons);
        let cleared = self.runs.cleared.contains(&origin);
        let mut wanted: Vec<(MobSeed, [i32; 3], bool)> = Vec::new();
        if let Some(at) = roster.boss.filter(|_| !cleared) {
            wanted.push((
                self.content.mob_seed(kinds.boss, level, MobRank::Boss),
                at,
                true,
            ));
        }
        for &at in &roster.elites {
            wanted.push((
                self.content
                    .mob_seed(kinds.dungeon_mob, level, MobRank::Elite),
                at,
                false,
            ));
        }
        for &at in &roster.enemies {
            wanted.push((
                self.content
                    .mob_seed(kinds.dungeon_mob, level, MobRank::Normal),
                at,
                false,
            ));
        }
        let max = self.content.data.tuning().world.max_mobs;
        let room = max.saturating_sub(self.mobs.len());
        wanted.truncate(room);
        let mut boss = None;
        let mut mobs = Vec::new();
        let mut born = Vec::new();
        for (seed, at, is_boss) in wanted {
            let view = self.born(&seed, stand(at), at, 0.0, now);
            if is_boss {
                boss = Some(view.entity);
            }
            mobs.push(view.entity);
            born.push(view);
        }
        debug!(world = %self.world.id, kit = %dungeon.kit.name, mobs = mobs.len(), boss = boss.is_some(), "a dungeon woke");
        // Its teleporters, each end taking a player to the other (crate::dungeon_runs).
        let mut props = Vec::new();
        for &(a, b) in &roster.teleporters {
            for (here, there) in [(a, b), (b, a)] {
                let mut end = crate::dungeon_runs::RunProp::new(
                    self.ids.next(),
                    crate::dungeon_runs::Prop::Teleporter,
                    stand(here),
                );
                let [x, y, z] = stand(there);
                end.partner = Some([x + 1.5, y, z]);
                props.push(end);
            }
        }
        let shown: Vec<WorldEvent> = props
            .iter()
            .map(crate::dungeon_runs::RunProp::shown)
            .collect();
        self.runs.runs.insert(
            origin,
            Run {
                dungeon,
                biome,
                boss,
                mobs,
                props,
                quiet_since: None,
            },
        );
        // Activated a moment after their births, as `!spawn`'s are (OBSERVED 40 ms).
        let due = now + crate::dungeon_runs::ACTIVATE_AFTER;
        self.runs
            .activations
            .extend(born.iter().map(|view| (due, view.entity)));
        born.iter()
            .map(|view| WorldEvent::MobSpawned(view.clone()))
            .chain(shown)
            .flat_map(|event| self.to_all(&event))
            .collect()
    }

    /// Where a dungeon's portal takes the player of `session` ([`crate::dungeon_runs`]): for a
    /// completion portal the start of its dungeon, for a teleporter its partner; the portal
    /// `named` within tuning.yaml's `dungeons.portal_reach`, or without one the nearest within that
    /// reach; `None` when there is none.
    pub(crate) fn portal_use(
        &self,
        session: SessionId,
        named: Option<EntityId>,
    ) -> Option<[f32; 3]> {
        use crate::dungeon_runs::{Prop, start_of};
        let reach = self.content.data.tuning().dungeons.portal_reach;
        let player = self.players.get(&session)?;
        if player.death.is_some() {
            return None;
        }
        let at = player.position.to_array();
        self.runs
            .runs
            .values()
            .flat_map(|run| run.props.iter().map(move |prop| (run, prop)))
            .filter(|(_, prop)| matches!(prop.prop, Prop::Completion | Prop::Teleporter))
            .filter(|(_, prop)| named.is_none_or(|entity| entity == prop.entity))
            .map(|(run, prop)| (crate::mobs::distance(at, prop.position), run, prop))
            .filter(|(away, _, _)| *away <= reach)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, run, prop)| match prop.prop {
                Prop::Teleporter => prop.partner.unwrap_or(prop.position),
                _ => start_of(&run.dungeon),
            })
    }

    /// The spawner's part of the tick ([`crate::spawner`]): the residents killed are gone for
    /// good; every spawner `check` (tuning.yaml) the columns new to a living player's stream
    /// circle are populated, the awake residents no living player has been near for long enough
    /// go back to sleep, and the sleeping ones a living player came near wake.
    fn tick_spawner(&mut self, now: Instant) -> Vec<Outgoing> {
        use crate::spawner::{State, populate};
        let tuning = self.content.data.tuning().spawner;
        let max_mobs = self.content.data.tuning().world.max_mobs;
        // A resident whose mob is gone, not put to sleep, was killed (or taken away).
        let alive: BTreeMap<EntityId, [f32; 3]> = self
            .mobs
            .iter()
            .filter(|mob| mob.remove_at.is_none())
            .map(|mob| (mob.view.entity, mob.brain.position(now)))
            .collect();
        let killed: Vec<EntityId> = self
            .spawner
            .awake
            .keys()
            .filter(|mob| !alive.contains_key(mob))
            .copied()
            .collect();
        for mob in killed {
            self.spawner.settle(mob, State::Dead);
        }
        if self.spawner.next_check.is_some_and(|at| now < at) {
            return Vec::new();
        }
        self.spawner.next_check = Some(now + tuning.check);
        let Some(ground) = self.adventure_ground() else {
            return Vec::new();
        };
        let near: Vec<[f32; 3]> = self
            .players
            .values()
            .filter(|player| player.death.is_none())
            .map(|player| player.position.to_array())
            .collect();
        // On the ground plane: a player underground has the mobs of the ground above it.
        let flat = |a: [f32; 3], b: [f32; 3]| (a[0] - b[0]).hypot(a[2] - b[2]);
        // The columns new to a player's stream circle get their residents.
        let radius = self
            .config
            .stream
            .map_or(crate::stream::STREAM_RADIUS, |stream| stream.radius);
        let offsets = crate::stream::stream_offsets(radius);
        let open = OpenGround {
            ground: &ground,
            bounds: &self.config.bounds,
        };
        let spawn = self.generator.spawn().to_array();
        let seed = u64::from(ground.world().seed);
        let (data, known) = (&self.content.data, &self.content.mob_kinds);
        let is_known = |kind| known.is_empty() || known.contains_key(&data.mob(kind).name);
        let mut fresh = 0;
        for at in &near {
            #[allow(clippy::cast_possible_truncation)]
            let here = column_origin(at[0].floor() as i32, at[2].floor() as i32);
            for &[dx, dz] in &offsets {
                let origin = [here[0] + dx * COLUMN_EDGE, here[1] + dz * COLUMN_EDGE];
                if self.spawner.columns.contains_key(&origin) {
                    continue;
                }
                let residents = populate(seed, origin, &open, spawn, data, &is_known);
                self.spawner.settle_column(origin, residents);
                fresh += 1;
            }
        }
        // Those nobody has been near for long enough go back to sleep.
        let mut asleep = Vec::new();
        for (mob, (_, _, since)) in &mut self.spawner.awake {
            let Some(&at) = alive.get(mob) else {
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
            self.mobs.retain(|kept| kept.view.entity != mob);
            events.extend(self.to_all(&WorldEvent::MobRemoved { mob, position }));
        }
        // The sleeping ones a player came near wake, the nearest columns first.
        let level = ground.world().tier.get();
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let reach = (tuning.wake_radius / COLUMN_EDGE as f32).ceil() as i32 + 1;
        let mut waking: Vec<([i32; 2], usize)> = Vec::new();
        for at in &near {
            #[allow(clippy::cast_possible_truncation)]
            let here = column_origin(at[0].floor() as i32, at[2].floor() as i32);
            for dx in -reach..=reach {
                for dz in -reach..=reach {
                    let origin = [here[0] + dx * COLUMN_EDGE, here[1] + dz * COLUMN_EDGE];
                    let Some(column) = self.spawner.columns.get(&origin) else {
                        continue;
                    };
                    for (index, (resident, state)) in column.iter().enumerate() {
                        #[allow(clippy::cast_precision_loss)]
                        let home = resident.home.map(|v| v as f32);
                        let home = [home[0] + 0.5, home[1], home[2] + 0.5];
                        if *state == State::Asleep
                            && flat(*at, home) <= tuning.wake_radius
                            && !waking.contains(&(origin, index))
                        {
                            waking.push((origin, index));
                        }
                    }
                }
            }
        }
        let mut born = Vec::new();
        for (origin, index) in waking {
            if self.spawner.awake.len() >= tuning.awake_cap || self.mobs.len() >= max_mobs {
                break;
            }
            let Some((resident, _)) = self
                .spawner
                .columns
                .get(&origin)
                .and_then(|column| column.get(index))
                .cloned()
            else {
                continue;
            };
            let seed = self
                .content
                .mob_seed(resident.kind, level, crate::mobs::MobRank::Normal);
            let view = self.born(
                &seed,
                crate::dungeon_runs::stand(resident.home),
                resident.home,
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
            .extend(born.iter().map(|view| (due, view.entity)));
        events.extend(
            born.iter()
                .flat_map(|view| self.to_all(&WorldEvent::MobSpawned(view.clone()))),
        );
        events
    }

    /// The broken chests whose removal fell due by `now` go.
    fn remove_broken(&mut self, now: Instant) -> Vec<Outgoing> {
        let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.runs.broken)
            .into_iter()
            .partition(|(at, _, _)| *at <= now);
        self.runs.broken = later;
        due.into_iter()
            .flat_map(|(_, entity, position)| {
                self.to_all(&WorldEvent::PropRemoved { entity, position })
            })
            .collect()
    }

    /// The strike's hits on the dungeons' chests that `reaches` accepts, or for a shot the
    /// first along its line from `shot` (module docs of [`crate::dungeon_runs`]): each loses one
    /// hit, and a chest at 0 is taken out of its dungeon and goes a moment later. Returns the hits
    /// for every player present and the chests broken, with where they stood, their biome and
    /// the world's zone level.
    fn strike_chests(
        &mut self,
        attacker: EntityId,
        kind: HitKind,
        reaches: &dyn Fn([f32; 3]) -> bool,
        shot: Option<([f32; 3], [f32; 3])>,
        now: Instant,
    ) -> (Vec<Outgoing>, Vec<BrokenChest>) {
        use crate::dungeon_runs::Prop;
        let removal = self.content.data.tuning().dungeons.break_removal;
        let level = self
            .adventure_ground()
            .map_or(1, |ground| ground.world().tier.get());
        let chests = || {
            self.runs.runs.values().flat_map(|run| {
                run.props
                    .iter()
                    .filter(|prop| matches!(prop.prop, Prop::Chest(_)) && prop.health > 0)
            })
        };
        let hit: Vec<EntityId> = match shot {
            Some((origin, direction)) => shot_hits(
                origin,
                direction,
                chests().map(|prop| (prop.entity, prop.position)),
            )
            .map(|(_, entity)| entity)
            .into_iter()
            .collect(),
            None => chests()
                .filter(|prop| reaches(prop.position))
                .map(|prop| prop.entity)
                .collect(),
        };
        let loss = self.content.data.chest_per_hit();
        let mut told = Vec::new();
        let mut broken = Vec::new();
        for entity in hit {
            for run in self.runs.runs.values_mut() {
                let Some(index) = run.props.iter().position(|prop| prop.entity == entity) else {
                    continue;
                };
                let prop = &mut run.props[index];
                prop.health = prop.health.saturating_sub(loss);
                debug!(world = %self.world.id, left = prop.health, "a dungeon's chest was hit");
                told.push(WorldEvent::PropHit {
                    entity,
                    attacker,
                    kind,
                    health_after: prop.health,
                });
                if prop.health == 0 {
                    let gone = run.props.remove(index);
                    if let Prop::Chest(biome) = gone.prop {
                        broken.push((gone.position, biome, level));
                    }
                    self.runs
                        .broken
                        .push((now + removal, gone.entity, gone.position));
                }
            }
        }
        let events = told.iter().flat_map(|event| self.to_all(event)).collect();
        (events, broken)
    }

    /// The activations of the dungeons' mobs due by `now`, of those still kept.
    fn activate_due(&mut self, now: Instant) -> Vec<Outgoing> {
        let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.runs.activations)
            .into_iter()
            .partition(|(at, _)| *at <= now);
        self.runs.activations = later;
        due.into_iter()
            .filter(|(_, mob)| self.mobs.iter().any(|kept| kept.view.entity == *mob))
            .flat_map(|(_, mob)| self.to_all(&WorldEvent::MobActivated { mob }))
            .collect()
    }

    /// Clears the woken dungeon at `origin` when its boss died: its chest where the boss fell,
    /// its completion portals.
    fn clear_if_won(&mut self, origin: [i32; 3], now: Instant) -> Vec<Outgoing> {
        use crate::dungeon_runs::{Prop, Roster, RunProp, stand};
        let Some(run) = self.runs.runs.get(&origin) else {
            return Vec::new();
        };
        let Some(boss) = run.boss else {
            return Vec::new();
        };
        let fell = match self.mobs.iter().find(|mob| mob.view.entity == boss) {
            Some(mob) if mob.remove_at.is_none() => return Vec::new(),
            Some(mob) => mob.brain.position(now),
            // Gone since its death, or taken away by an admin (then no chest).
            None => match self.runs.fallen.iter().find(|(mob, _)| *mob == boss) {
                Some(&(_, at)) => at,
                None => return Vec::new(),
            },
        };
        let biome = run.biome;
        let roster = Roster::of(&run.dungeon, &self.content.data.tuning().dungeons);
        let mut props = vec![RunProp::new(self.ids.next(), Prop::Chest(biome), fell)];
        if roster.completions.is_empty() {
            props.push(RunProp::new(
                self.ids.next(),
                Prop::Completion,
                [fell[0] + 3.0, fell[1], fell[2]],
            ));
        }
        for at in roster.completions {
            props.push(RunProp::new(self.ids.next(), Prop::Completion, stand(at)));
        }
        self.runs.cleared.insert(origin);
        let mut events: Vec<Outgoing> = props
            .iter()
            .flat_map(|prop| self.to_all(&prop.shown()))
            .collect();
        events.extend(self.to_all(&WorldEvent::DungeonsCleared));
        if let Some(run) = self.runs.runs.get_mut(&origin) {
            run.boss = None;
            for prop in &props {
                debug!(world = %self.world.id, prop = ?prop.prop, at = ?prop.position, "a dungeon's prop");
            }
            run.props.extend(props);
            debug!(world = %self.world.id, kit = %run.dungeon.kit.name, "a dungeon was cleared");
        }
        events
    }

    /// Puts the woken dungeon at `origin` to sleep: its live mobs and its props go.
    fn sleep(&mut self, origin: [i32; 3], now: Instant) -> Vec<Outgoing> {
        let Some(run) = self.runs.runs.remove(&origin) else {
            return Vec::new();
        };
        let mut gone = Vec::new();
        self.mobs.retain(|mob| {
            let ours = run.mobs.contains(&mob.view.entity);
            if ours && mob.remove_at.is_none() {
                gone.push(WorldEvent::MobRemoved {
                    mob: mob.view.entity,
                    position: mob.brain.position(now),
                });
            }
            !(ours && mob.remove_at.is_none())
        });
        gone.extend(run.props.iter().map(|prop| WorldEvent::PropRemoved {
            entity: prop.entity,
            position: prop.position,
        }));
        debug!(world = %self.world.id, kit = %run.dungeon.kit.name, "a dungeon slept");
        gone.iter().flat_map(|event| self.to_all(event)).collect()
    }

    /// Whether the dungeon whose root's plug sits at `origin` was cleared while the world is
    /// loaded ([`crate::dungeon_runs`]).
    #[must_use]
    pub fn dungeon_cleared(&self, origin: [i32; 3]) -> bool {
        self.runs.cleared.contains(&origin)
    }

    /// The props of the woken dungeons, for a player who comes later.
    fn show_props(&self, session: SessionId) -> Vec<Outgoing> {
        let mut shown: Vec<Outgoing> = self
            .runs
            .runs
            .values()
            .flat_map(|run| run.props.iter())
            .map(|prop| Outgoing::new(session, prop.shown()))
            .collect();
        if !self.runs.cleared.is_empty() {
            shown.push(Outgoing::new(session, WorldEvent::DungeonsCleared));
        }
        shown
    }

    /// [`WorldEvent::MobActivated`] of each of `mobs` this world still keeps, to each of `told`
    /// still present: per player, the mobs in spawn order.
    pub(crate) fn activate_mobs(&self, mobs: &[EntityId], told: &[SessionId]) -> Vec<Outgoing> {
        let activated: Vec<EntityId> = self
            .mobs
            .iter()
            .map(|mob| mob.view.entity)
            .filter(|entity| mobs.contains(entity))
            .collect();
        told.iter()
            .copied()
            .filter(|session| self.players.contains_key(session))
            .flat_map(|session| {
                activated
                    .iter()
                    .map(move |&mob| Outgoing::new(session, WorldEvent::MobActivated { mob }))
            })
            .collect()
    }

    /// What the player of `session`, who comes after the births, is shown of each live mob at
    /// `now`, in spawn order: its birth and its activation, the effects it holds with their
    /// entries ([`crate::effects`]), then where it is and how it moves when that is no longer
    /// where and how it was born, its AI state when it is not idle, a stunned mob's AI flags, a
    /// fighting shooter's slows, and its health when it is hurt.
    pub(crate) fn show_mobs(&self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        let mut events = Vec::new();
        for mob in self.mobs.iter().filter(|mob| mob.remove_at.is_none()) {
            let entity = mob.view.entity;
            let mut show = |event| events.push(Outgoing::new(session, event));
            show(WorldEvent::MobSpawned(mob.view.clone()));
            show(WorldEvent::MobActivated { mob: entity });
            // The effects it holds and their entries, before its slows (crate::effects::show).
            for event in self.shown_mob_effects(mob) {
                show(event);
            }
            let position = mob.brain.position(now);
            if mob.brain.moving() || position != mob.view.position {
                show(WorldEvent::MobMoved {
                    mob: entity,
                    position,
                    yaw: mob.brain.yaw(),
                    look: mob.brain.look(),
                    velocity: mob.brain.velocity(),
                });
            }
            if let Some(state) = mob.brain.shown_state() {
                show(WorldEvent::MobState { mob: entity, state });
            }
            // docs/abilities-plan.md step 5: a stunned mob's AI bit; its stun and stuneffect came
            // with the effects shown after its activation.
            if mob.brain.stunned() {
                show(WorldEvent::MobAiFlags {
                    mob: entity,
                    flags: crate::effects::ai_flags(true),
                });
            }
            // A fighting shooter's slows, after the chase's state took its walking slow off, each
            // with the sheet's count once it is on, the effects' mods counted (crate::mobs::sheet).
            if let Some((walk, cast)) = mob.brain.shown_slows() {
                if walk.is_some() {
                    show(WorldEvent::MobPace {
                        mob: entity,
                        slow: walk,
                        casting: false,
                        size: mob.sheet.size_with(true, false),
                    });
                }
                if cast.is_some() {
                    show(WorldEvent::MobCast {
                        mob: entity,
                        ability: mob.view.ability,
                        slow: cast,
                        walking: walk.is_some(),
                        size: mob.sheet.size_with(walk.is_some(), true),
                    });
                }
            }
            if mob.brain.health() < mob.view.max_health {
                show(WorldEvent::MobHealth {
                    mob: entity,
                    health: mob.brain.health(),
                });
            }
        }
        events.extend(self.show_props(session));
        events
    }

    /// Takes every spawned mob away, the dead ones not yet gone among them, and tells every player
    /// present where each was at `now`. Returns how many there were.
    pub(crate) fn despawn_mobs(&mut self, now: Instant) -> (usize, Vec<Outgoing>) {
        let mobs = std::mem::take(&mut self.mobs);
        let gone: Vec<WorldEvent> = std::mem::take(&mut self.bullets)
            .iter()
            .map(|bullet| WorldEvent::BulletGone {
                bullet: bullet.entity,
                position: bullet.at(now),
            })
            .chain(mobs.iter().map(|mob| WorldEvent::MobRemoved {
                mob: mob.view.entity,
                position: mob.brain.position(now),
            }))
            .collect();
        let events = self
            .players
            .keys()
            .flat_map(|&to| {
                gone.iter()
                    .map(move |event| Outgoing::new(to, event.clone()))
            })
            .collect();
        debug!(world = %self.world.id, mobs = mobs.len(), "mobs despawned");
        (mobs.len(), events)
    }

    // ----- combat (crate::combat) -----

    /// Sets whether a hit that takes a player to 0 kills it, as by default, or knocks it out
    /// ([`crate::Registry::set_player_death`]), for every hit on a player from now on.
    pub(crate) fn set_deaths(&mut self, on: bool) {
        self.deaths = on;
    }

    /// A strike of the player of `session` at `now` with the attack `damage` (crate::combat): the
    /// live mobs it reaches lose health, chase the attacker or die, each in index order with the
    /// rolls of `dice` for a critical and a double hit; in a PvP world the other players it
    /// reaches and `sees` are hurt after them, each with its rolls. A shot whose origin lies
    /// farther than [`SHOT_ORIGIN_SLACK`] from the attacker hits nothing and rolls nothing.
    pub(crate) fn strike(
        &mut self,
        session: SessionId,
        strike: Strike,
        damage: &DamageInfo,
        now: Instant,
        dice: &mut Dice,
        sees: &dyn Fn(EntityId) -> bool,
    ) -> Result<StrikeOutcome, WorldError> {
        let attacker = self
            .players
            .get(&session)
            .ok_or(WorldError::UnknownSession(session))?;
        let (attacker_entity, at) = (attacker.entity, attacker.position.to_array());
        let attacker_stats = CombatStats::of(&attacker.stats);
        let attacker_class = attacker.class;
        if attacker.death.is_some() {
            debug!(session = %session, "a strike of a dead player; ignored");
            return Ok(StrikeOutcome::default());
        }
        // The live mobs near, for the log: where a strike was aimed from and what stood by.
        let near: Vec<(&str, [f32; 3])> = self
            .mobs
            .iter()
            .filter(|mob| mob.remove_at.is_none())
            .map(|mob| (mob.view.kind.as_str(), mob.brain.position(now)))
            .filter(|(_, position)| crate::mobs::distance(at, *position) <= 12.0)
            .collect();
        trace!(session = %session, ?strike, ?at, ?near, "a strike's reach");
        // In a PvP world, the other living players the attacker sees are targets too.
        let players: Vec<(SessionId, EntityId, [f32; 3])> = if self.world.pvp {
            self.players
                .iter()
                .filter(|&(&other, player)| {
                    other != session && player.death.is_none() && sees(player.entity)
                })
                .map(|(&other, player)| (other, player.entity, player.position.to_array()))
                .collect()
        } else {
            Vec::new()
        };
        let mobs = &self.mobs;
        let mobs_where = |hits: &dyn Fn([f32; 3]) -> bool| -> Vec<usize> {
            mobs.iter()
                .enumerate()
                .filter(|(_, mob)| mob.remove_at.is_none())
                .filter(|(_, mob)| hits(mob.brain.position(now)))
                .map(|(index, _)| index)
                .collect()
        };
        let players_where = |hits: &dyn Fn([f32; 3]) -> bool| -> Vec<SessionId> {
            players
                .iter()
                .filter(|(_, _, position)| hits(*position))
                .map(|(other, _, _)| *other)
                .collect()
        };
        let (hit, victims): (Vec<usize>, Vec<SessionId>) = match strike {
            Strike::Swing { .. } | Strike::Ability | Strike::Melee { .. } => {
                let reaches = |target: [f32; 3]| strike_reaches(&strike, at, target);
                (mobs_where(&reaches), players_where(&reaches))
            }
            Strike::Shot { origin, direction } => {
                let [dx, dy, dz] = [origin[0] - at[0], origin[1] - at[1], origin[2] - at[2]];
                if (dx * dx + dy * dy + dz * dz).sqrt() > SHOT_ORIGIN_SLACK {
                    debug!(session = %session, "a shot from away from its shooter; refused");
                    return Ok(StrikeOutcome::default());
                }
                let mob = shot_hits(
                    origin,
                    direction,
                    mobs.iter()
                        .filter(|mob| mob.remove_at.is_none())
                        .map(|mob| (mob.view.entity, mob.brain.position(now))),
                );
                let player = shot_hits(
                    origin,
                    direction,
                    players
                        .iter()
                        .map(|(_, entity, position)| (*entity, *position)),
                );
                // A shot stops at the first target along its line.
                let mob_index = |entity: EntityId| -> Vec<usize> {
                    mobs.iter()
                        .position(|mob| mob.view.entity == entity)
                        .into_iter()
                        .collect()
                };
                let victim = |entity: EntityId| -> Vec<SessionId> {
                    players
                        .iter()
                        .filter(|(_, target, _)| *target == entity)
                        .map(|(other, _, _)| *other)
                        .collect()
                };
                match (mob, player) {
                    (Some((to_mob, mob)), Some((to_player, _))) if to_mob <= to_player => {
                        (mob_index(mob), Vec::new())
                    }
                    (_, Some((_, player))) => (Vec::new(), victim(player)),
                    (Some((_, mob)), None) => (mob_index(mob), Vec::new()),
                    (None, None) => (Vec::new(), Vec::new()),
                }
            }
        };
        let kind = HitKind::of(&strike);
        let mut events = Vec::new();
        let mut kills = 0u32;
        // docs/abilities-plan.md step 5: each hit's target side is `hits`', on today's path, so
        // type 4 stays as it is and a hit of 0 lands as one (crate::combat).
        let dealer = Dealer {
            entity: attacker_entity,
            session: Some(session),
            stats: attacker_stats,
            at: Some(at),
            kind,
            preferred: preferred_type(&self.content, attacker_class),
            path: HitPath::Today,
        };
        for &index in &hit {
            // Today's dealer deals every hit, so each lands.
            let Some(landing) =
                self.hit_mob(index, &dealer, damage, HitForm::Direct, now, &mut || {
                    dice.unit()
                })
            else {
                continue;
            };
            kills += landing.kills;
            events.extend(landing.events);
        }
        // A kill's experience grows with the world's zone level (ours: × (1 + level), a boss's
        // ten kills' worth), the engine's kills' rule too.
        events.extend(self.kill_experience(session, kills));
        for &victim in &victims {
            events.extend(
                self.hit_player(victim, &dealer, damage, HitForm::Direct, now, &mut || {
                    dice.unit()
                })
                .unwrap_or_default(),
            );
        }
        // The dungeons' chests it reaches; a shot only when it met no mob or player first.
        let shot = match strike {
            Strike::Shot { origin, direction } => Some((origin, direction)),
            _ => None,
        };
        let (chest_hits, broken_chests) =
            if shot.is_some() && !(hit.is_empty() && victims.is_empty()) {
                (Vec::new(), Vec::new())
            } else {
                let reaches = |target: [f32; 3]| strike_reaches(&strike, at, target);
                self.strike_chests(attacker_entity, kind, &reaches, shot, now)
            };
        events.extend(chest_hits);
        Ok(StrikeOutcome {
            hits: hit.len() + victims.len(),
            events,
            broken_chests,
        })
    }

    /// `amount` experience for the active class of `session`'s player (crate::progress): its
    /// [`WorldEvent::ExperienceGained`]; `None` when it is not here.
    fn grant(&mut self, session: SessionId, amount: u32) -> Option<WorldEvent> {
        let player = self.players.get_mut(&session)?;
        let class = player.class;
        let before = player.progress.get(&class).copied().unwrap_or_default();
        let (progress, levels) = before.gain(amount);
        player.progress.insert(class, progress);
        Some(WorldEvent::ExperienceGained {
            player: player.entity,
            class,
            amount,
            progress,
            levels,
        })
    }

    // ----- the tick -----

    /// The tick at `now` (crate::mobs, crate::combat, crate::wear): every mob thinks and the
    /// players are told what it does, dead mobs whose time is up go away, mobs' swings land, the
    /// spawns the damage over time's hits asked for are born and the players' bullets and ability
    /// entities fly, hit and go ([`crate::ability_entities`]), hurt players heal, worn blocks
    /// regrow and dead players learn that they may respawn; last, the players' interactions run
    /// their queues, the shots they let through firing their bullets, and their cooldowns tick
    /// ([`crate::abilities`]). The effects' hits and the entities' roll the instance's own dice and
    /// read its deaths switch.
    pub(crate) fn tick(&mut self, now: Instant) -> Vec<Outgoing> {
        let mut events = self.tick_dungeons(now);
        events.extend(self.tick_spawner(now));
        events.extend(self.tick_effects(now));
        // docs/abilities-plan.md step 5: the damage over time's ticks and end hits, after the ends.
        let damage = self.tick_damage(now);
        events.extend(damage.events);
        events.extend(self.tick_mobs(now));
        // docs/abilities-plan.md step 6: after the mobs moved, so that a projectile meets them
        // where they stand at this tick, the spawns the damage over time's f16 asked for, then the
        // entities' part, which leaves those born at this tick for the next
        // (crate::ability_entities).
        events.extend(self.run_spawns(damage.spawns, now));
        events.extend(self.tick_ability_entities(now));
        events.extend(self.regenerate(now));
        events.extend(self.regrow(now));
        events.extend(self.allow_respawns(now));
        let present: Vec<SessionId> = self.players.keys().copied().collect();
        events.extend(
            self.loot
                .due(now, &present, &self.content.data.tuning().loot),
        );
        let players = &self.players;
        let standing = |session: SessionId| players.get(&session).map(|p| p.position.to_array());
        events.extend(self.allies.tick(now, &standing, &present));
        // docs/abilities-plan.md step 3: after the hits, so that a death ends its interaction.
        events.extend(self.tick_abilities(now));
        events
    }

    /// The dead players whose tuning.yaml's `combat.respawn_delay_ms` ran out by `now` may respawn;
    /// each is told alone (crate::combat).
    fn allow_respawns(&mut self, now: Instant) -> Vec<Outgoing> {
        let delay = self.content.data.tuning().combat.respawn_delay;
        let mut told = Vec::new();
        for (&session, player) in &mut self.players {
            if let Some(death) = &mut player.death
                && !death.allowed
                && now.saturating_duration_since(death.at) >= delay
            {
                death.allowed = true;
                told.push(Outgoing::new(
                    session,
                    WorldEvent::RespawnAllowed {
                        entity: player.entity,
                    },
                ));
            }
        }
        told
    }

    /// The respawn of `session`'s dead player (crate::combat): it lives again at the world's spawn
    /// with its most health, and every player present is told. Refused while it lives or before
    /// its respawn is allowed.
    pub(crate) fn respawn(&mut self, session: SessionId) -> Result<Vec<Outgoing>, RespawnRefusal> {
        let spawn = self.spawn();
        let player = self
            .players
            .get_mut(&session)
            .ok_or(RespawnRefusal::NotInWorld)?;
        match player.death {
            None => return Err(RespawnRefusal::Alive),
            Some(death) if !death.allowed => return Err(RespawnRefusal::TooSoon),
            Some(_) => {}
        }
        player.death = None;
        player.health = Health::full(player.health.max);
        player.position = spawn;
        let event = WorldEvent::PlayerRespawned {
            entity: player.entity,
            health: player.health.max,
            spawn,
        };
        debug!(player = %player.entity, "a dead player respawned at the spawn");
        Ok(self
            .players
            .keys()
            .map(|&to| Outgoing::new(to, event.clone()))
            .collect())
    }

    /// The mobs' part of the tick: what each mob does, in spawn order, to every player present
    /// (they think with the players where they are at the tick's start), the removals due, then
    /// the swings that land.
    fn tick_mobs(&mut self, now: Instant) -> Vec<Outgoing> {
        // A bullet flies on after its mob is gone.
        if self.mobs.is_empty() && self.bullets.is_empty() {
            return Vec::new();
        }
        // The dead are out of the fight, and so is a player whose client still loads the world:
        // mobs neither aggro on them nor go on chasing them.
        let players: Vec<(EntityId, [f32; 3])> = self
            .players
            .values()
            .filter(|player| player.in_play())
            .map(|player| (player.entity, player.position.to_array()))
            .collect();
        let sessions: Vec<SessionId> = self.players.keys().copied().collect();
        // The mobs that chase each player at the tick's start, in spawn order, which is the order
        // of their entity ids: each gets its place around the player (crate::mobs::surround_offset).
        let mut chasers: BTreeMap<EntityId, Vec<EntityId>> = BTreeMap::new();
        for mob in &self.mobs {
            if let Some(target) = mob.brain.target() {
                chasers.entry(target).or_default().push(mob.view.entity);
            }
        }
        let mut told = Vec::new();
        let mut hits = Vec::new();
        let mut shots = Vec::new();
        // The mobs move over the world's blocks, which they are not part of.
        let mut mobs = std::mem::take(&mut self.mobs);
        let blocks = self.blocks();
        let surround = self.content.data.tuning().ai.surround_radius;
        for mob in &mut mobs {
            let entity = mob.view.entity;
            let place = mob.brain.target().and_then(|target| {
                let together = chasers.get(&target)?;
                let index = together.iter().position(|&other| other == entity)?;
                crate::mobs::surround_offset(index, together.len(), surround)
            });
            mob.brain.surround(place);
            for act in mob.brain.think(now, &players, &blocks) {
                let mut event = match act {
                    Act::Hit { target, power } => {
                        hits.push((entity, target, power));
                        continue;
                    }
                    Act::Shoot {
                        target,
                        from,
                        velocity,
                    } => {
                        shots.push((entity, mob.view.kind.clone(), target, from, velocity));
                        continue;
                    }
                    Act::Move {
                        position,
                        yaw,
                        look,
                        velocity,
                    } => WorldEvent::MobMoved {
                        mob: entity,
                        position,
                        yaw,
                        look,
                        velocity,
                    },
                    Act::Turn { yaw } => WorldEvent::MobTurned { mob: entity, yaw },
                    Act::Pace { slow, casting } => WorldEvent::MobPace {
                        mob: entity,
                        slow,
                        casting,
                        // The sheet's follow, below, writes it.
                        size: 0,
                    },
                    Act::Cast { slow, walking } => WorldEvent::MobCast {
                        mob: entity,
                        ability: mob.view.ability,
                        slow,
                        walking,
                        // The sheet's follow, below, writes it.
                        size: 0,
                    },
                    Act::Velocity { velocity } => WorldEvent::MobVelocity {
                        mob: entity,
                        velocity,
                    },
                    Act::Position {
                        position,
                        velocity,
                        yaw,
                    } => WorldEvent::MobPosition {
                        mob: entity,
                        position,
                        velocity,
                        yaw,
                    },
                    Act::State(state) => WorldEvent::MobState { mob: entity, state },
                    Act::Swing { target, slot } if slot > 0 => {
                        debug!(
                            world = %self.world.id,
                            kind = %mob.view.kind,
                            slot,
                            at = ?mob.brain.position(now),
                            "a mob's move"
                        );
                        WorldEvent::MobAttack {
                            mob: entity,
                            target,
                            slot,
                        }
                    }
                    Act::Swing { target, slot } => WorldEvent::MobAttack {
                        mob: entity,
                        target,
                        slot,
                    },
                    Act::Healed { health } => WorldEvent::MobHealed {
                        mob: entity,
                        health,
                    },
                };
                // Its sheet follows the slows its players are told, and a slow's event takes the
                // sheet's count then (crate::mobs::sheet).
                mob.sheet.follow(&mut event);
                told.push(event);
            }
        }
        self.mobs = mobs;
        // Last tick's bullets fly on before this tick's leave their mobs.
        let mut stops = Vec::new();
        told.extend(self.fly_bullets(now, &mut hits, &mut stops));
        for (mob, kind, target, from, velocity) in shots {
            let bullet = self.ids.next();
            let flight = self
                .mobs
                .iter()
                .find(|candidate| candidate.view.entity == mob)
                .and_then(|candidate| match candidate.brain.attack() {
                    MobAttack::Ranged(ranged) => Some(ranged.flight),
                    MobAttack::Melee => None,
                })
                .unwrap_or_default();
            self.bullets.push(Bullet {
                entity: bullet,
                mob,
                target,
                from,
                velocity,
                spawned: now,
                checked: now,
                flight,
                gone: None,
            });
            told.push(WorldEvent::MobShot {
                mob,
                kind,
                bullet,
                position: from,
                velocity,
            });
        }
        let fallen = &mut self.runs.fallen;
        self.mobs.retain(|mob| match mob.remove_at {
            Some(at) if at <= now => {
                let position = mob.brain.position(now);
                told.push(WorldEvent::MobRemoved {
                    mob: mob.view.entity,
                    position,
                });
                // A dungeon's boss that fell is looked for there ([`Instance::clear_if_won`]).
                fallen.push((mob.view.entity, position));
                false
            }
            _ => true,
        });
        let mut events: Vec<Outgoing> = told
            .iter()
            .flat_map(|event| {
                sessions
                    .iter()
                    .map(move |&to| Outgoing::new(to, event.clone()))
            })
            .collect();
        for (mob, target, power) in hits {
            events.extend(self.mob_hits(&sessions, mob, target, power, now));
        }
        // A stopping bullet's last velocity after its hit, as the official frame had it.
        events.extend(stops.into_iter().flat_map(|event: WorldEvent| {
            sessions
                .iter()
                .map(move |&to| Outgoing::new(to, event.clone()))
        }));
        events
    }

    /// The bullets' part of the tick (crate::mobs). Each one's way is checked a tick ahead, from
    /// where the last check ended: one whose path passes within the AI's `bullet_reach` of its
    /// target's middle hits it now (`hits`, landing as a swing does), and one that meets a block
    /// stops there; either is told the velocity that takes it to that point in a tick (`stops`,
    /// [`WorldEvent::BulletStopped`]), and one that flew its time out stops where it is. A bullet
    /// that stopped last tick is gone now. So the official server did it: the hit's frame held the
    /// bullet's `SetVelocity` along its way, scaled down to the impact (5 of 5 of the firefly's
    /// bullets), and its removal came in the next frame (OBSERVED, docs/research/s8-mob-attacks.md
    /// section 8.2).
    fn fly_bullets(
        &mut self,
        now: Instant,
        hits: &mut Vec<(EntityId, EntityId, f32)>,
        stops: &mut Vec<WorldEvent>,
    ) -> Vec<WorldEvent> {
        if self.bullets.is_empty() {
            return Vec::new();
        }
        let targets: HashMap<EntityId, [f32; 3]> = self
            .players
            .values()
            .filter(|player| player.in_play())
            .map(|player| (player.entity, player.position.to_array()))
            .collect();
        let mut bullets = std::mem::take(&mut self.bullets);
        let blocks = self.blocks();
        let ai = self.content.data.tuning().ai;
        let mut told = Vec::new();
        bullets.retain_mut(|bullet| {
            if let Some(position) = bullet.gone {
                told.push(WorldEvent::BulletGone {
                    bullet: bullet.entity,
                    position,
                });
                return false;
            }
            let ahead = now + crate::mobs::TICK;
            let (from, to) = (bullet.at(bullet.checked), bullet.at(ahead));
            bullet.checked = ahead;
            let mut stop = |bullet: &mut Bullet, at: [f32; 3]| {
                bullet.gone = Some(at);
                stops.push(WorldEvent::BulletStopped {
                    bullet: bullet.entity,
                    velocity: bullet.velocity_to(now, at),
                });
            };
            if let Some(feet) = targets.get(&bullet.target) {
                let middle = [feet[0], feet[1] + ai.aim_height, feet[2]];
                let (near, nearest) = nearest_on(from, to, middle);
                if near <= ai.bullet_reach {
                    hits.push((bullet.mob, bullet.target, 1.0));
                    stop(bullet, nearest);
                    return true;
                }
            }
            if let Some(at) = first_block(from, to, &blocks) {
                stop(bullet, at);
            } else if now.saturating_duration_since(bullet.spawned) >= bullet.flight {
                bullet.gone = Some(bullet.at(now));
            }
            true
        });
        self.bullets = bullets;
        told
    }

    /// The swing of the mob `mob` lands on the player entity `target` (crate::combat): it costs
    /// what its swing deals ([`crate::mobs::MobSeed::swing`], by default tuning.yaml's
    /// `combat.mob_hit_share` of the player's maximum health) times its incoming factor, and a hit
    /// that would leave it below 1 kills it (or with the deaths switch off knocks it out); every
    /// player present is told. A player already dead takes no hit. Its shields act on it first, and
    /// a hit they took to nothing tells nobody (docs/abilities-plan.md step 5; crate::combat).
    fn mob_hits(
        &mut self,
        sessions: &[SessionId],
        mob: EntityId,
        target: EntityId,
        power: f32,
        now: Instant,
    ) -> Vec<Outgoing> {
        let attacker = self
            .mobs
            .iter()
            .find(|candidate| candidate.view.entity == mob)
            .map(|candidate| {
                (
                    candidate.brain.position(now),
                    candidate.stats,
                    candidate.swing,
                )
            });
        let from = attacker.map(|(at, _, _)| at);
        let (mob_stats, mut swing) = attacker.map_or(
            (
                crate::mobs::base_stats(),
                crate::mobs::mob_swing(&self.content.data),
            ),
            |(_, stats, swing)| (stats, swing),
        );
        // A boss's move hits with its share of the boss's swing (crate::mobs::BossMove).
        if power.is_finite() && power > 0.0 && (power - 1.0).abs() > f32::EPSILON {
            swing.health_share *= power;
            #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
            {
                swing.flat = (swing.flat as f32 * power) as i64;
            }
        }
        let Some(victim) = self
            .players
            .iter()
            .find(|(session, player)| player.entity == target && sessions.contains(session))
            .filter(|(_, player)| player.in_play())
            .map(|(&session, _)| session)
        else {
            return Vec::new();
        };
        // docs/abilities-plan.md step 5: its hit's target side is `hits`', on today's path
        // (crate::combat).
        let dealer = Dealer {
            entity: mob,
            session: None,
            stats: mob_stats,
            at: from,
            kind: HitKind::Mob,
            preferred: PreferredType::Classless,
            path: HitPath::Today,
        };
        // The mob's swing through the client's formula with its stats and the player's (seam 3):
        // a mob rolls no critical or double hit. Today's dealer deals every hit.
        self.hit_player(victim, &dealer, &swing, HitForm::Direct, now, &mut || 1.0)
            .unwrap_or_default()
    }

    /// Hurt players heal by tuning.yaml's `combat.regen_share` of their maximum every tuning.yaml's
    /// `combat.regen_period` up to it, and every player present is told, in session order (OBSERVED
    /// cadence, s8-mob-attacks section 5). Every player's energy regenerates, telling nobody
    /// ([`crate::energy`]; at each tick, ours, so that a change of its stats counts from the tick
    /// it falls in).
    fn regenerate(&mut self, now: Instant) -> Vec<Outgoing> {
        let combat = self.content.data.tuning().combat;
        let mut healed = Vec::new();
        for player in self.players.values_mut() {
            player.energy(now);
            if player.death.is_some() {
                continue;
            }
            let health = &mut player.health;
            if health.now >= health.max || health.regen_at.is_some_and(|at| at > now) {
                continue;
            }
            health.now = (health.now + health.max * combat.regen_share).min(health.max);
            health.regen_at = Some(now + combat.regen_period);
            healed.push(WorldEvent::HealthRegenerated {
                entity: player.entity,
                health: health.now,
                full: health.now >= health.max,
            });
        }
        healed
            .iter()
            .flat_map(|event| {
                self.players
                    .keys()
                    .map(move |&to| Outgoing::new(to, event.clone()))
            })
            .collect()
    }

    /// Worn blocks not hit for tuning.yaml's `wear.regrow_after_ms` regrow, in position order, and
    /// every player present is told.
    fn regrow(&mut self, now: Instant) -> Vec<Outgoing> {
        let due = self
            .wear
            .regrown(now, self.content.data.tuning().wear.regrow_after);
        self.players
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
            .players
            .get_mut(&session)
            .ok_or(WorldError::UnknownSession(session))?;
        Ok(std::mem::replace(&mut player.loading, false))
    }

    // ----- block wear (crate::wear) -----

    /// A hit of `damage` at `now` on the block at `pos`, whose maximum health is `max`: the damage
    /// it does, at most what the block has left.
    pub(crate) fn wear_block(&mut self, pos: BlockPos, max: u32, damage: u32, now: Instant) -> u32 {
        self.wear.hit(pos, max, damage, now)
    }

    /// The block at `pos` was placed or taken away: its wear ends without a regrowth.
    pub(crate) fn forget_wear(&mut self, pos: BlockPos) {
        self.wear.forget(pos);
    }

    /// The maximum health of the block at `pos` when the client lets the block tool of power
    /// `power` in the hands of the player entity `hitter` hit it, `None` when one of its gates
    /// refuses (FACT, docs/research/protocol-map/mining.md section 2.2): the cell the client is
    /// shown there ([`Instance::cell_at`], in the variant the protection switch puts in force)
    /// holds a block whose hardness the tool's power reaches, its data word lacks wire bit 30
    /// ([`PROTECTED_CELL_BIT`]), and its column is owned by no entity or by `hitter` (the open
    /// variant releases every owner). The maximum is its kind's ([`block_kinds::max_health`]).
    fn tool_max_health(&self, pos: BlockPos, hitter: EntityId, power: u32) -> Option<u32> {
        let open = self.is_open();
        let cell = self.cell_at(pos, open)?;
        let hard = block_kinds::hardness(cell.kind, block_kinds::variant(cell.data)) > power;
        if !cell.is_solid() || hard || cell.data & PROTECTED_CELL_BIT != 0 {
            return None;
        }
        let owner = self
            .column_terrain()
            .and_then(ColumnTerrain::set)
            .and_then(|set| set.column(column_origin(pos.x, pos.z)))
            .filter(|column| column.applies_owner())
            .map_or(0, |column| column.owner().unwrap_or(0));
        if !open && owner != 0 && owner != hitter.0 {
            return None;
        }
        Some(block_kinds::max_health(
            cell.kind,
            block_kinds::variant(cell.data),
        ))
    }

    /// `events` to every player present, player by player, each player's in their order.
    fn each_to_all(&self, events: &[WorldEvent]) -> Vec<Outgoing> {
        self.players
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
        self.players
            .get(&session)
            .map(|player| (player.entity, player.account))
            .ok_or(WorldError::UnknownSession(session))
    }

    /// One hit of the block tool `tool` at `now` by the player of `session` on the blocks at
    /// `positions` (crate::wear): those on a cell without a placed object that the client's gates
    /// let it hit ([`Instance::tool_max_health`]) wear down against their kinds' maxima.
    pub(crate) fn hit_blocks(
        &mut self,
        session: SessionId,
        positions: &[BlockPos],
        tool: BlockTool,
        now: Instant,
    ) -> Result<ToolHits, WorldError> {
        let (hitter, _) = self.hitter(session)?;
        // What the client's gates let the tool hit, and the maximum of each; the wear changes
        // neither, so they are read before the hits are kept.
        let targets: Vec<(BlockPos, u32)> = positions
            .iter()
            .copied()
            .filter(|&pos| self.object_at(pos).is_none() && !self.block_at(pos).is_air())
            .filter_map(|pos| Some((pos, self.tool_max_health(pos, hitter, tool.power)?)))
            .collect();
        let mut hits = Vec::new();
        let mut worn_out = Vec::new();
        for (pos, max) in targets {
            let amount = self.wear.hit(pos, max, tool.damage, now);
            // Never 0: the client takes a hit of 0 as the end of the block's crack.
            if amount == 0 {
                continue;
            }
            hits.push(WorldEvent::BlockDamaged {
                pos,
                amount,
                power: tool.power,
                hitter,
            });
            if self.wear.damage(pos) >= max {
                worn_out.push(pos);
            }
        }
        Ok(ToolHits {
            events: self.each_to_all(&hits),
            worn_out,
        })
    }

    /// One hit of an attack of `tool`'s power and damage at `now` by the player of `session` on
    /// the blocks `reach` reaches from its feet (crate::attack): those on a cell without a placed
    /// object whose block the world holds and the client's gates let it hit, as
    /// [`Instance::hit_blocks`] decides them. A dead player hits nothing.
    pub(crate) fn attack_blocks(
        &mut self,
        session: SessionId,
        reach: AttackReach,
        tool: BlockTool,
        now: Instant,
    ) -> Result<ToolHits, WorldError> {
        let player = self
            .players
            .get(&session)
            .ok_or(WorldError::UnknownSession(session))?;
        if player.death.is_some() {
            return Ok(ToolHits::default());
        }
        let feet = player.position;
        let open = self.is_open();
        let standing =
            |pos: BlockPos| self.object_at(pos).is_none() && !self.block_at(pos).is_air();
        let positions = attack::cells(
            &reach,
            feet,
            |pos| standing(pos) && self.cell_at(pos, open).is_some_and(|cell| cell.is_solid()),
            |pos| {
                standing(pos)
                    && self
                        .cell_at(pos, open)
                        .is_some_and(|cell| attack::is_plant(cell.kind))
            },
        );
        debug!(world = %self.world.id, ?reach, cells = positions.len(), "an attack's cells");
        self.hit_blocks(session, &positions, tool, now)
    }

    /// One hit of the block tool `tool` at `now` by the player of `session` on the placed objects
    /// standing on `positions` that it may take (its own, or any when `takes_any`): each wears
    /// down against tuning.yaml's `wear.object_max_health` (crate::wear).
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
            let max = self.content.data.tuning().wear.object_max_health;
            let amount = self.wear.hit(pos, max, tool.damage, now);
            if self.wear.damage(pos) >= max {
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
    /// `pos` away (crate::wear): the edit to air, and when it applies the rest of the block's
    /// health as one last hit for every player present, where the client's gates let the tool hit
    /// the block, and the end of its wear.
    pub(crate) fn break_block(
        &mut self,
        session: SessionId,
        pos: BlockPos,
        tool: BlockTool,
    ) -> Result<EditApplied, WorldError> {
        let (hitter, _) = self.hitter(session)?;
        // What the block has left, while it still stands.
        let rest = self
            .tool_max_health(pos, hitter, tool.power)
            .map(|max| max.saturating_sub(self.wear.damage(pos)));
        let applied = self.edit(session, pos, Block::Air)?;
        if applied.change.is_none() {
            return Ok(applied);
        }
        self.wear.forget(pos);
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

    // ----- cornerstones -----

    /// Checks where `session`'s owner would place a cornerstone anchored at `anchor`.
    pub(crate) fn cornerstone_site(
        &self,
        session: SessionId,
        anchor: BlockPos,
    ) -> Result<VolumePermit, WorldError> {
        let owner = self.account_of(session)?;
        let geometry = self
            .config
            .cornerstones
            .ok_or(CornerstoneRejection::NotAllowed(self.world.id))?;
        let volume = geometry
            .volume_at(anchor)
            .ok_or(CornerstoneRejection::OutOfBounds)?;
        Ok(guard::authorize_volume(&self.rules(), owner, volume)?)
    }

    /// Places a cornerstone with its saved content and shows it to everyone present. The volume
    /// is checked again against the current state.
    pub(crate) fn place_cornerstone(
        &mut self,
        site: VolumePermit,
        voxels: BTreeMap<u32, Block>,
        revision: Option<u32>,
        unsaved: bool,
    ) -> Result<Vec<Outgoing>, WorldError> {
        let permit = guard::authorize_volume(&self.rules(), site.owner(), site.volume())?;
        let cornerstone = PlacedCornerstone::new(self.world.id, permit, voxels, revision, unsaved);
        let mut changes: Vec<BlockChange> = cornerstone
            .blocks()
            .filter(|&(pos, block)| self.block_at(pos) != block)
            .map(|(pos, block)| BlockChange { pos, block })
            .collect();
        changes.sort_unstable_by_key(|change| change.pos);
        let (owner, volume) = (cornerstone.owner(), cornerstone.volume());
        self.cornerstones.insert(owner, cornerstone);
        let mut events = self.to_all(&WorldEvent::CornerstonePlaced { owner, volume });
        if !changes.is_empty() {
            events.extend(self.to_all(&WorldEvent::BlocksChanged(changes)));
        }
        info!(world = %self.world.id, account = %owner, %volume, ?revision, "cornerstone placed");
        Ok(events)
    }

    /// Removes `owner`'s cornerstone and shows the world beneath to everyone present.
    pub(crate) fn take_cornerstone(
        &mut self,
        owner: AccountId,
    ) -> Option<(PlacedCornerstone, Vec<Outgoing>)> {
        let cornerstone = self.cornerstones.remove(&owner)?;
        let mut changes: Vec<BlockChange> = cornerstone
            .blocks()
            .filter_map(|(pos, block)| {
                let now = self.block_at(pos);
                (now != block).then_some(BlockChange { pos, block: now })
            })
            .collect();
        changes.sort_unstable_by_key(|change| change.pos);
        let mut events = self.to_all(&WorldEvent::CornerstoneRemoved {
            owner,
            volume: cornerstone.volume(),
        });
        if !changes.is_empty() {
            events.extend(self.to_all(&WorldEvent::BlocksChanged(changes)));
        }
        info!(world = %self.world.id, account = %owner, "cornerstone removed");
        Some((cornerstone, events))
    }

    pub(crate) fn cornerstone_mut(&mut self, owner: AccountId) -> Option<&mut PlacedCornerstone> {
        self.cornerstones.get_mut(&owner)
    }

    pub(crate) fn cornerstones_mut(&mut self) -> impl Iterator<Item = &mut PlacedCornerstone> {
        self.cornerstones.values_mut()
    }
}

// ----- docs/abilities-plan.md step 6: the ability entities (crate::ability_entities) -----

impl Instance {
    /// The parts the ability entities read ([`crate::ability_entities`]): the world's blocks as
    /// its players are shown them among them.
    pub(crate) fn entity_view(&self) -> crate::ability_entities::View<'_> {
        crate::ability_entities::View {
            entities: &self.ability_entities,
            players: &self.players,
            mobs: &self.mobs,
            content: &self.content,
            pvp: self.world.pvp,
            blocks: self.blocks(),
        }
    }

    /// The ability entities, to change ([`crate::ability_entities`]).
    pub(crate) fn entities_mut(&mut self) -> &mut crate::ability_entities::AbilityEntities {
        &mut self.ability_entities
    }
}

/// A shooting mob's bullet in flight (crate::mobs).
#[derive(Debug, Clone)]
struct Bullet {
    /// Its entity id, from the registry's counter.
    entity: EntityId,
    /// The mob that shot it, and the player entity it was shot at.
    mob: EntityId,
    target: EntityId,
    /// Where it left the mob, and how fast it flies.
    from: [f32; 3],
    velocity: [f32; 3],
    /// When it left the mob, and up to when its way is checked.
    spawned: Instant,
    checked: Instant,
    /// How long it flies at most ([`crate::mobs::Ranged::flight`]).
    flight: std::time::Duration,
    /// Where it stopped, when it did: it is gone at the next tick.
    gone: Option<[f32; 3]>,
}

impl Bullet {
    /// Where it is at `at`.
    fn at(&self, at: Instant) -> [f32; 3] {
        let seconds = at.saturating_duration_since(self.spawned).as_secs_f32();
        [
            self.from[0] + self.velocity[0] * seconds,
            self.from[1] + self.velocity[1] * seconds,
            self.from[2] + self.velocity[2] * seconds,
        ]
    }

    /// The velocity along its way that takes it from where it is at `now` to `stop` in a tick
    /// ([`crate::mobs::TICK`]); none when it is there or past it already.
    fn velocity_to(&self, now: Instant, stop: [f32; 3]) -> [f32; 3] {
        let here = self.at(now);
        let left = [stop[0] - here[0], stop[1] - here[1], stop[2] - here[2]];
        let square = self.velocity.iter().map(|axis| axis * axis).sum::<f32>();
        if square <= f32::EPSILON {
            return [0.0; 3];
        }
        let along = self
            .velocity
            .iter()
            .zip(left)
            .map(|(axis, left)| axis * left)
            .sum::<f32>()
            / square;
        let share = along.max(0.0) / crate::mobs::TICK.as_secs_f32();
        self.velocity.map(|axis| axis * share)
    }
}

/// How near the segment from `a` to `b` passes `point`, and its point nearest to it.
fn nearest_on(a: [f32; 3], b: [f32; 3], point: [f32; 3]) -> (f32, [f32; 3]) {
    let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let ap = [point[0] - a[0], point[1] - a[1], point[2] - a[2]];
    let length = ab[0] * ab[0] + ab[1] * ab[1] + ab[2] * ab[2];
    let t = if length > 0.0 {
        ((ap[0] * ab[0] + ap[1] * ab[1] + ap[2] * ab[2]) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let nearest = [a[0] + ab[0] * t, a[1] + ab[1] * t, a[2] + ab[2] * t];
    let gap = [
        point[0] - nearest[0],
        point[1] - nearest[1],
        point[2] - nearest[2],
    ];
    (
        (gap[0] * gap[0] + gap[1] * gap[1] + gap[2] * gap[2]).sqrt(),
        nearest,
    )
}

/// The first point of the segment from `a` to `b`, in steps of a quarter block, inside a block of
/// `terrain`; `None` when it meets none.
fn first_block(a: [f32; 3], b: [f32; 3], terrain: &impl Terrain) -> Option<[f32; 3]> {
    let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let length = (ab[0] * ab[0] + ab[1] * ab[1] + ab[2] * ab[2]).sqrt();
    // A bullet flies a few blocks a tick, so the steps are few.
    let steps = (length / 0.25).ceil().max(1.0) as u32;
    (1..=steps).find_map(|step| {
        let t = step as f32 / steps as f32;
        let at = [a[0] + ab[0] * t, a[1] + ab[1] * t, a[2] + ab[2] * t];
        terrain
            .solid(at.map(|axis| axis.floor() as i32))
            .then_some(at)
    })
}

/// The open ground of an adventure world as [`crate::spawner::populate`] reads it.
struct OpenGround<'a> {
    ground: &'a crate::AdventureGround,
    bounds: &'a Aabb,
}

impl crate::spawner::Ground for OpenGround<'_> {
    /// On the ground's top, above the sea, out of a cave's mouth, away from the dungeons and
    /// inside the world's bounds.
    fn floor(&self, x: i32, z: i32) -> Option<i32> {
        let height = self.ground.height(x, z);
        (height > crate::adventure::SEA_LEVEL
            && !self.ground.open(x, z)
            && self.ground.dungeons_covering(x, z, 8).is_empty()
            && self.bounds.contains(x, height + 1, z))
        .then_some(height + 1)
    }

    fn biome(&self, x: i32, z: i32) -> crate::worlds::Biome {
        self.ground
            .zone_at(x, z)
            .map_or(crate::worlds::Biome::Sea, |zone| {
                self.ground.recipe().zones[zone].biome
            })
    }
}
