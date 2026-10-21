//! The registry: every loaded instance, which session is in which, and every operation troved
//! calls on the world.
//!
//! The registry is the one place that changes instances, so it also keeps the invariants that span
//! them: a session and an account are in at most one world, an account's cornerstone is placed in
//! at most one world, and events never leave the instance they concern. Instances are loaded on
//! demand through a [`WorldFactory`] (which supplies terrain and settings) and the store.
//!
//! Every method that touches the store takes `&mut Store`; troved holds the store behind its mutex
//! and runs the registry off the async runtime (trove-store's crate docs), so blocking SQLite
//! calls are fine here.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::sync::Arc;
use std::time::Instant;

use tracing::{error, info, warn};
use trove_store::{
    Aabb, AccountId, Actor, AreaId, AuditRecord, NewObject, NewWorld, ObjectId, ProfileMeta,
    ProtectedArea, Store, World, WorldId, WorldKind,
};

use crate::block::{Block, BlockCatalog};
use crate::class::ClassId;
use crate::content::WorldContent;
use crate::cornerstone;
use crate::error::{CornerstoneRejection, WorldError};
use crate::events::{BlockChange, EntityId, Outgoing, SessionId};
use crate::geom::{BlockPos, Position, Rotation};
use crate::guard::Protection;
use crate::instance::{
    Arrival, EditApplied, InitialArea, Instance, InstanceConfig, InstanceSetup, StampedCell,
};
use crate::objects::{ObjectSpec, ObjectView};
use crate::provisional;
use crate::terrain::FlatTerrain;
use crate::voxels::{self, VoxelSet};

/// What a [`WorldFactory`] is asked to set up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorldSpec<'a> {
    /// The world's name.
    pub name: &'a str,
    /// Hub or adventure.
    pub kind: WorldKind,
    /// Its seed.
    pub seed: Option<i64>,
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
        })
    }
}

/// Registry settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegistryOptions {
    /// The actor recorded for the server's own audited writes (creating the hub and its protected
    /// centre). Default: [`Actor::server`].
    pub server: Actor,
    /// Name of the hub world. Default: [`provisional::HUB_WORLD_NAME`].
    pub hub_name: String,
    /// With a starter class, classes are owned (trove-store's class collection): a player owns
    /// the starter from its first join and the classes granted since ([`Registry::grant_class`]),
    /// and switches only to those. `None`, the default, makes every class available.
    pub starter_class: Option<ClassId>,
}

impl Default for RegistryOptions {
    fn default() -> Self {
        Self {
            server: Actor::server(),
            hub_name: provisional::HUB_WORLD_NAME.into(),
            starter_class: None,
        }
    }
}

/// Longest in-game name [`Registry::join`] accepts, as trove-store's display names.
const MAX_NAME_CHARS: usize = 64;

/// Who joins a world.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayerSeed {
    /// The local account (troved resolves it from the login; never a Glyph id here).
    pub account: AccountId,
    /// In-game name, shown to the other players; `None` uses the account's display name. Like
    /// trove-store's display names it must be 1 to 64 characters, not blank, without `@` (never an
    /// email) and without control characters.
    pub name: Option<String>,
    /// The entity id the player gets, when the host chooses it; `None` takes the instance's next
    /// id. troved hands entity ids out at the world login, before the player enters, from one
    /// counter for the whole process, so the id is known to the entry messages and unique across
    /// worlds. A chosen id must not be 0 nor held by a player present
    /// ([`WorldError::EntityInUse`]); the instance's own ids continue above the highest chosen one.
    /// Keeping chosen ids unique over the instance's lifetime is the host's job.
    pub entity: Option<EntityId>,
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
    /// A seed with the account's display name and the instance's next entity id.
    pub fn new(account: AccountId) -> Self {
        Self {
            account,
            name: None,
            entity: None,
        }
    }

    /// This seed with an entity id the host chose (see [`PlayerSeed::entity`]).
    #[must_use]
    pub fn with_entity(mut self, entity: EntityId) -> Self {
        self.entity = Some(entity);
        self
    }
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

/// The answer to a world-change request: where the player goes. troved turns it into the wire
/// flow (unknown until S7c: an in-session portal message or a reconnect to another world address,
/// docs/03-investigation-answers.md §2.6) and then either calls [`Registry::transfer`] or, when
/// the client reconnects, [`Registry::leave`] and [`Registry::join`] with `to`.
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
    /// The object, as stored.
    pub object: ObjectView,
    /// [`crate::WorldEvent::ObjectPlaced`] for every player of the world, the placer included.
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
    /// The objects for every player of the world.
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

/// Most blocks one [`Registry::admin_stamp`] places; ours (docs/showcase.md W6). The castle of the
/// owner's check, `e_f_castle_01`, has 38,292 voxels; 7 of the 966 `e_` blueprints of 103-455 have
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

/// What a flush wrote.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FlushReport {
    /// Edit cells written.
    pub chunks_written: usize,
    /// Cornerstone revisions saved.
    pub cornerstones_saved: usize,
}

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
    /// Cornerstone blobs whose save failed when their owner left; retried by every flush and
    /// used instead of the store's latest revision if the owner places the cornerstone first.
    pending_saves: BTreeMap<AccountId, Vec<u8>>,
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
        if cells > 0 || cornerstones > 0 || !self.pending_saves.is_empty() {
            warn!(
                cells,
                cornerstones,
                pending = self.pending_saves.len(),
                "world registry dropped with unsaved changes; troved must call flush_all before shutdown"
            );
        }
    }
}

fn require_admin(actor: Actor, action: &'static str) -> Result<(), WorldError> {
    if actor.is_admin() {
        Ok(())
    } else {
        Err(WorldError::AdminRequired { action, actor })
    }
}

/// One audit row about `world` (trove-store's target form, `world:<id>`), its note `note` and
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
    /// A registry with no instance loaded yet; call [`Registry::ensure_hub`] next.
    pub fn new(
        content: Arc<WorldContent>,
        factory: Box<dyn WorldFactory>,
        options: RegistryOptions,
    ) -> Self {
        Self {
            content,
            factory,
            options,
            instances: BTreeMap::new(),
            sessions: HashMap::new(),
            hub: None,
            cornerstone_hosts: BTreeMap::new(),
            pending_saves: BTreeMap::new(),
        }
    }

    // ----- reads -----

    /// The shared content tables.
    pub fn content(&self) -> &Arc<WorldContent> {
        &self.content
    }

    /// The hub, once [`Registry::ensure_hub`] has run.
    pub fn hub(&self) -> Option<WorldId> {
        self.hub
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

    fn located(&self, session: SessionId) -> Result<(WorldId, &Instance), WorldError> {
        let world = self
            .world_of(session)
            .ok_or(WorldError::UnknownSession(session))?;
        let instance = self
            .instances
            .get(&world)
            .ok_or(WorldError::UnknownSession(session))?;
        Ok((world, instance))
    }

    fn located_mut(&mut self, session: SessionId) -> Result<&mut Instance, WorldError> {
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

    // ----- worlds -----

    /// Loads the hub, creating it on first start: a hub world named
    /// [`RegistryOptions::hub_name`] with the factory's initial protected areas (the centre),
    /// both audited with [`RegistryOptions::server`]. If defining an area fails after the world
    /// was created, the error is returned and the hub stays without it; an admin defines it with
    /// `trovectl world protect`.
    ///
    /// The initial areas are defined once per hub. A hub that exists already but never had a
    /// protected area (created by a troved build without this crate) gets them now, audited the
    /// same way. "Never" is read from the audit log: once any `world.protect` row names the hub,
    /// nothing is added again, so an area an admin removed stays removed across restarts.
    pub fn ensure_hub(&mut self, store: &mut Store) -> Result<WorldId, WorldError> {
        let name = self.options.hub_name.clone();
        let world = match store.worlds().get_by_name(&name)? {
            Some(world) if world.kind == WorldKind::Hub => {
                self.define_initial_areas_once(store, &world)?;
                world
            }
            Some(world) => {
                return Err(WorldError::InvalidConfig(format!(
                    "world {name:?} ({}) is a {} world, not a hub",
                    world.id, world.kind
                )));
            }
            None => {
                let actor = self.options.server;
                self.create(
                    store,
                    actor,
                    &WorldSpec {
                        name: &name,
                        kind: WorldKind::Hub,
                        seed: None,
                    },
                )?
            }
        };
        self.load(store, world.id)?;
        self.hub = Some(world.id);
        Ok(world.id)
    }

    /// Defines the factory's initial protected areas of an existing world unless any protected
    /// area was ever defined for it (an audited `world.protect` row names it, or one exists).
    fn define_initial_areas_once(
        &mut self,
        store: &mut Store,
        world: &World,
    ) -> Result<(), WorldError> {
        // trove-store's audit targets name worlds as `world:<id>` (its audit module docs).
        let target = format!("world:{}", world.id.0);
        let protected_before = store
            .audit()
            .tail(usize::MAX, Some("world.protect"))?
            .iter()
            .any(|entry| entry.target.as_deref() == Some(target.as_str()));
        if protected_before || !store.worlds().protected_areas(world.id)?.is_empty() {
            return Ok(());
        }
        let setup = self.factory.setup(&WorldSpec {
            name: &world.name,
            kind: world.kind,
            seed: world.seed,
        })?;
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
        if !matches!(spec.kind, WorldKind::Hub | WorldKind::Adventure) {
            return Err(WorldError::InvalidConfig(format!(
                "{} worlds are not run as instances",
                spec.kind
            )));
        }
        let setup = self.factory.setup(spec)?;
        setup.config.validate()?;
        let world = store.worlds().create(
            actor,
            &NewWorld {
                name: spec.name.to_owned(),
                kind: spec.kind,
                seed: spec.seed,
                profile_id: Some(setup.generator.profile_id()),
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
                    "world created without its initial protected area; define it with trovectl world protect"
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
        self.create(store, actor, &WorldSpec { name, kind, seed })
    }

    /// `trovectl world create`: like [`Registry::create_world`], audited with the admin actor.
    pub fn admin_create_world(
        &mut self,
        store: &mut Store,
        actor: Actor,
        name: &str,
        kind: WorldKind,
        seed: Option<i64>,
    ) -> Result<World, WorldError> {
        require_admin(actor, "world.create")?;
        self.create(store, actor, &WorldSpec { name, kind, seed })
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
        if !matches!(row.kind, WorldKind::Hub | WorldKind::Adventure) {
            return Err(WorldError::UnsupportedKind {
                world,
                kind: row.kind,
            });
        }
        let setup = self.factory.setup(&WorldSpec {
            name: &row.name,
            kind: row.kind,
            seed: row.seed,
        })?;
        let instance = Instance::open(
            store,
            row,
            setup.config,
            setup.generator,
            Arc::clone(&self.content),
        )?;
        self.instances.insert(world, instance);
        Ok(())
    }

    /// Writes a world's edits and unloads it. Refused while players are in it. Returns whether it
    /// was loaded.
    pub fn unload(&mut self, store: &mut Store, world: WorldId) -> Result<bool, WorldError> {
        let Some(instance) = self.instances.get_mut(&world) else {
            return Ok(false);
        };
        if instance.player_count() > 0 {
            return Err(WorldError::WorldBusy {
                world,
                players: instance.player_count(),
            });
        }
        instance.flush(store)?;
        self.instances.remove(&world);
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

    // ----- presence -----

    /// With a starter class ([`RegistryOptions::starter_class`]): an account that owns no class is
    /// given the starter (a gameplay write), and a stored class it does not own gives way to the
    /// starter. Without one, `class` as it is.
    fn owned_class(
        &self,
        store: &mut Store,
        account: AccountId,
        class: ClassId,
    ) -> Result<ClassId, WorldError> {
        let Some(starter) = self.options.starter_class else {
            return Ok(class);
        };
        let starter_key = &self
            .content
            .classes
            .get(starter)
            .ok_or(WorldError::UnknownClass(starter))?
            .key;
        let owned = store.profile().owned_classes(account)?;
        if owned.is_empty() {
            store.profile().grant_class_local(account, starter_key)?;
            return Ok(starter);
        }
        Ok(if self.owns(&owned, class) {
            class
        } else {
            starter
        })
    }

    /// Whether the class keys `owned` hold `class`.
    fn owns(&self, owned: &[String], class: ClassId) -> bool {
        self.content
            .classes
            .get(class)
            .is_some_and(|entry| owned.iter().any(|key| key.eq_ignore_ascii_case(&entry.key)))
    }

    fn stored_class(&self, store: &mut Store, account: AccountId) -> Result<ClassId, WorldError> {
        let fallback = || {
            self.content
                .classes
                .default_class()
                .ok_or_else(|| WorldError::InvalidContent("the class table is empty".into()))
        };
        let stored = store
            .profile()
            .load(account)?
            .meta
            .and_then(|meta| meta.value.active_class_id)
            .map(ClassId);
        match stored {
            Some(class) if self.content.classes.contains(class) => Ok(class),
            Some(class) => {
                warn!(account = %account, class = %class, "stored class is not in the class table; using the default class");
                fallback()
            }
            None => fallback(),
        }
    }

    /// Puts a session's player into a world (loading it if needed) with the class stored in its
    /// profile (`profile_meta.active_class_id`), else the default class. The account must exist
    /// and be allowed, neither the session nor the account may be in a world already, and a name
    /// given in the seed must pass [`PlayerSeed`]'s rules.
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
        let class = self.stored_class(store, seed.account)?;
        let class = self.owned_class(store, seed.account, class)?;
        self.load(store, world)?;
        let instance = self
            .instances
            .get_mut(&world)
            .ok_or(WorldError::UnknownWorld(world))?;
        let events = instance.join(
            session,
            Arrival {
                account: seed.account,
                name: seed.name.or(account.display_name),
                class,
                entity: seed.entity,
            },
        )?;
        self.sessions.insert(session, world);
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

    /// Picks up `account`'s cornerstone from `world` when it is placed there: removes it, then
    /// saves it if it changed. A failed save keeps the blob for the next flush.
    fn pick_up(
        &mut self,
        store: &mut Store,
        world: WorldId,
        account: AccountId,
    ) -> (Vec<Outgoing>, Result<Option<u32>, WorldError>) {
        if self.cornerstone_hosts.get(&account) != Some(&world) {
            return (Vec::new(), Ok(None));
        }
        self.cornerstone_hosts.remove(&account);
        let Some((cornerstone, events)) = self
            .instances
            .get_mut(&world)
            .and_then(|instance| instance.take_cornerstone(account))
        else {
            return (Vec::new(), Ok(None));
        };
        if !cornerstone.is_unsaved() {
            return (events, Ok(None));
        }
        let saved = match cornerstone.encode(&self.content.blocks) {
            Err(err) => {
                error!(account = %account, error = %err, "cornerstone could not be encoded; its unsaved edits are lost");
                Err(WorldError::Encode(err))
            }
            Ok(blob) => match store.cornerstones().save(account, &blob, None) {
                Ok(revision) => {
                    info!(account = %account, revision, "cornerstone saved on leave");
                    Ok(Some(revision))
                }
                Err(err) => {
                    warn!(account = %account, error = %err, "saving the cornerstone failed; it stays in memory and the next flush retries");
                    self.pending_saves.insert(account, blob);
                    Err(err.into())
                }
            },
        };
        (events, saved)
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
        let (player, mut events) = self
            .instances
            .get_mut(&world)
            .and_then(|instance| instance.remove_player(session))
            .ok_or(WorldError::UnknownSession(session))?;
        self.sessions.remove(&session);
        let (pickup, cornerstone) = self.pick_up(store, world, player.account);
        events.extend(pickup);
        let flushed = match self.instances.get_mut(&world) {
            Some(instance) => instance.flush(store),
            None => Ok(0),
        };
        let saved = match (cornerstone, flushed) {
            (Ok(cornerstone_revision), Ok(chunks_written)) => Ok(SaveSummary {
                cornerstone_revision,
                chunks_written,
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
        Ok(Departure {
            world,
            account: player.account,
            events,
            saved,
        })
    }

    /// A player moved or turned. Positions must be finite and within
    /// [`InstanceConfig::movement_margin`] of the world's bounds.
    pub fn move_player(
        &mut self,
        session: SessionId,
        position: Position,
        rotation: Rotation,
    ) -> Result<Vec<Outgoing>, WorldError> {
        self.located_mut(session)?
            .move_player(session, position, rotation)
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
        let position = instance
            .player_state(session)
            .map(|player| player.position)
            .ok_or(WorldError::UnknownSession(session))?;
        instance.move_player(session, position, rotation)
    }

    /// A player switches class. Every class of the catalog is available (MVP 4). The class is
    /// stored first (`profile_meta.active_class_id`, keeping the row's other fields), then the
    /// others are told; if the store fails nothing changes.
    pub fn switch_class(
        &mut self,
        store: &mut Store,
        session: SessionId,
        class: ClassId,
    ) -> Result<Vec<Outgoing>, WorldError> {
        if !self.content.classes.contains(class) {
            return Err(WorldError::UnknownClass(class));
        }
        let (_, instance) = self.located(session)?;
        let player = instance
            .player_state(session)
            .ok_or(WorldError::UnknownSession(session))?;
        if player.class == class {
            return Ok(Vec::new());
        }
        let account = player.account;
        if self.options.starter_class.is_some()
            && !self.owns(&store.profile().owned_classes(account)?, class)
        {
            return Err(WorldError::ClassNotOwned(class));
        }
        persist_class(store, account, class)?;
        self.located_mut(session)?.set_class(session, class)
    }

    /// Grants `class` to the player of `session` (a gameplay write to trove-store's class
    /// collection), so that it may switch to it. Returns whether the player did not own it before.
    pub fn grant_class(
        &mut self,
        store: &mut Store,
        session: SessionId,
        class: ClassId,
    ) -> Result<bool, WorldError> {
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
        Ok(store.profile().grant_class_local(account, key)?)
    }

    // ----- blocks -----

    /// A player edits a block. Refused outside the world's bounds, inside any protected area,
    /// inside another player's cornerstone, or for a block that is not in the palette
    /// ([`WorldError::EditRejected`] carries the block really there). Accepted world edits are
    /// written by the next flush; edits inside the player's own cornerstone belong to the
    /// cornerstone.
    pub fn edit_block(
        &mut self,
        session: SessionId,
        pos: BlockPos,
        block: Block,
    ) -> Result<EditApplied, WorldError> {
        self.located_mut(session)?.edit(session, pos, block)
    }

    // ----- placed objects -----

    /// A player places an object spawned from `path` on the block cell `cell`, turned by
    /// `rotation` quarter turns (crate::objects). Refused ([`WorldError::EditRejected`]) outside
    /// the world's bounds, inside a protected area or another player's cornerstone, on a cell
    /// that holds a block or an object, past [`crate::MAX_WORLD_OBJECTS`], or for a path or
    /// rotation that cannot be stored. The object is stored at once (a gameplay write, not
    /// audited) and shown to every player of the world.
    pub fn place_object(
        &mut self,
        store: &mut Store,
        session: SessionId,
        path: &str,
        cell: BlockPos,
        rotation: u8,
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
        instance
            .check_object_site(Some(account), &spec, &HashSet::new())
            .map_err(|reason| instance.object_rejection(cell, reason))?;
        let stored = store.objects().place(
            world,
            &NewObject {
                path: spec.path,
                pos: cell.to_array(),
                rotation,
                owner: Some(account),
            },
        )?;
        let object = ObjectView::from(stored);
        let events = instance.add_object(object.clone());
        Ok(ObjectPlacement { object, events })
    }

    /// A player takes its own object at `cell` away. Refused ([`WorldError::EditRejected`]) when
    /// none stands there, when it is not the player's, or where the guard refuses the player an
    /// edit (outside the bounds, protected, another's cornerstone). Removed from the store at once
    /// (not audited) and from every player's view. Admins take any object with
    /// [`Registry::admin_remove_objects`].
    pub fn remove_object(
        &mut self,
        store: &mut Store,
        session: SessionId,
        cell: BlockPos,
    ) -> Result<ObjectRemoval, WorldError> {
        let (world, account) = self.account_in(session)?;
        let instance = self
            .instances
            .get_mut(&world)
            .ok_or(WorldError::UnknownSession(session))?;
        let id = instance
            .check_object_removal(account, cell)
            .map_err(|reason| instance.object_rejection(cell, reason))?;
        store.objects().remove(id)?;
        let (object, events) = instance
            .take_object(id)
            .ok_or(WorldError::UnknownSession(session))?;
        Ok(ObjectRemoval { object, events })
    }

    // ----- cornerstones -----

    /// Places the player's cornerstone with its anchor at `anchor`, restoring its latest saved
    /// revision (or, when a save failed earlier, the content still in memory). Refused when the
    /// world takes no cornerstones, the cornerstone is already placed somewhere, or the volume
    /// leaves the bounds or touches a protected area or another cornerstone. An unreadable save
    /// refuses the placement ([`WorldError::CorruptCornerstone`]) rather than start over and let
    /// later saves push the old revisions out.
    pub fn place_cornerstone(
        &mut self,
        store: &mut Store,
        session: SessionId,
        anchor: BlockPos,
    ) -> Result<CornerstonePlacement, WorldError> {
        let (world, owner) = self.account_in(session)?;
        if let Some(&host) = self.cornerstone_hosts.get(&owner) {
            return Err(CornerstoneRejection::AlreadyPlaced(host).into());
        }
        let (_, instance) = self.located(session)?;
        let site = instance.cornerstone_site(session, anchor)?;
        let (volume, size) = (site.volume(), site.size());
        let (content, revision, unsaved) = match self.pending_saves.get(&owner) {
            Some(blob) => {
                let content = voxels::decode(blob, &self.content.blocks).map_err(|source| {
                    WorldError::CorruptCornerstone {
                        account: owner,
                        revision: 0,
                        source,
                    }
                })?;
                (content, None, true)
            }
            None => match store.cornerstones().latest(owner)? {
                Some(saved) => {
                    let content = voxels::decode(&saved.voxel_blob, &self.content.blocks).map_err(
                        |source| WorldError::CorruptCornerstone {
                            account: owner,
                            revision: saved.revision,
                            source,
                        },
                    )?;
                    (content, Some(saved.revision), false)
                }
                None => (
                    VoxelSet {
                        dims: size,
                        ..VoxelSet::default()
                    },
                    None,
                    false,
                ),
            },
        };
        let unresolved = content.unresolved;
        let (voxels, outside) = cornerstone::fit(content, size);
        let dropped = unresolved + outside;
        if dropped > 0 {
            warn!(
                account = %owner,
                unresolved,
                outside,
                "part of the saved cornerstone could not be restored"
            );
        }
        let restored = voxels.len();
        let instance = self.located_mut(session)?;
        let events = instance.place_cornerstone(site, voxels, revision, unsaved)?;
        self.cornerstone_hosts.insert(owner, world);
        self.pending_saves.remove(&owner);
        Ok(CornerstonePlacement {
            world,
            volume,
            revision,
            restored,
            dropped,
            events,
        })
    }

    /// Saves the player's placed cornerstone as a new revision (the store keeps the newest 20)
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
        let blob = cornerstone.encode(blocks).map_err(WorldError::Encode)?;
        let revision = store.cornerstones().save(owner, &blob, None)?;
        cornerstone.mark_saved(revision);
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
            let blob = cornerstone.encode(blocks).map_err(WorldError::Encode)?;
            let revision = store.cornerstones().save(owner, &blob, None)?;
            cornerstone.mark_saved(revision);
            Some(revision)
        } else {
            None
        };
        let (taken, events) = instance
            .take_cornerstone(owner)
            .ok_or(CornerstoneRejection::NotPlaced)?;
        self.cornerstone_hosts.remove(&owner);
        Ok(CornerstoneRemoval {
            volume: taken.volume(),
            revision,
            events,
        })
    }

    // ----- world change -----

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
    /// saves, as [`Registry::leave`]) and joins the new one with the same class and name.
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
        let player = self
            .located(session)?
            .1
            .player_state(session)
            .cloned()
            .ok_or(WorldError::UnknownSession(session))?;
        let departure = self.leave(store, session)?;
        let target = self
            .instances
            .get_mut(&decision.to)
            .ok_or(WorldError::UnknownWorld(decision.to))?;
        // A transfer takes the target instance's next entity id: troved does not transfer yet
        // (world changes wait for S7c), and a host that does passes its own id through a leave
        // and a join instead.
        let events = target.join(
            session,
            Arrival {
                account: player.account,
                name: player.name,
                class: player.class,
                entity: None,
            },
        )?;
        self.sessions.insert(session, decision.to);
        info!(session = %session, from = %decision.from, to = %decision.to, "player transferred");
        Ok(TransferOutcome { departure, events })
    }

    // ----- persistence -----

    fn retry_pending_saves(
        &mut self,
        store: &mut Store,
        report: &mut FlushReport,
        failure: &mut Option<WorldError>,
    ) {
        let accounts: Vec<AccountId> = self.pending_saves.keys().copied().collect();
        for account in accounts {
            let Some(blob) = self.pending_saves.get(&account) else {
                continue;
            };
            match store.cornerstones().save(account, blob, None) {
                Ok(revision) => {
                    self.pending_saves.remove(&account);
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

    /// troved's timer: writes each world's edits once they are due ([`crate::FlushPolicy`]) and
    /// retries cornerstone saves that failed. Every instance is tried; the first error is
    /// returned and what failed stays pending.
    pub fn flush_due(
        &mut self,
        store: &mut Store,
        now: Instant,
    ) -> Result<FlushReport, WorldError> {
        let mut report = FlushReport::default();
        let mut failure = None;
        for instance in self.instances.values_mut() {
            match instance.flush_due(store, now) {
                Ok(written) => report.chunks_written += written,
                Err(err) => {
                    warn!(world = %instance.id(), error = %err, "writing block edits failed; they stay pending");
                    failure.get_or_insert(err);
                }
            }
        }
        self.retry_pending_saves(store, &mut report, &mut failure);
        failure.map_or(Ok(report), Err)
    }

    /// Writes everything unsaved: every world's edits, every placed cornerstone that changed
    /// (one new revision each; the cornerstones stay placed) and the pending saves. Call it on
    /// shutdown. Every write is tried; the first error is returned.
    pub fn flush_all(&mut self, store: &mut Store) -> Result<FlushReport, WorldError> {
        let mut report = FlushReport::default();
        let mut failure = None;
        let blocks = &self.content.blocks;
        for instance in self.instances.values_mut() {
            let world = instance.id();
            match instance.flush(store) {
                Ok(written) => report.chunks_written += written,
                Err(err) => {
                    warn!(world = %world, error = %err, "writing block edits failed; they stay pending");
                    failure.get_or_insert(err);
                }
            }
            for cornerstone in instance
                .cornerstones_mut()
                .filter(|cornerstone| cornerstone.is_unsaved())
            {
                let owner = cornerstone.owner();
                let saved = cornerstone
                    .encode(blocks)
                    .map_err(WorldError::Encode)
                    .and_then(|blob| {
                        store
                            .cornerstones()
                            .save(owner, &blob, None)
                            .map_err(WorldError::from)
                    });
                match saved {
                    Ok(revision) => {
                        cornerstone.mark_saved(revision);
                        report.cornerstones_saved += 1;
                    }
                    Err(err) => {
                        warn!(world = %world, account = %owner, error = %err, "saving a cornerstone failed");
                        failure.get_or_insert(err);
                    }
                }
            }
        }
        self.retry_pending_saves(store, &mut report, &mut failure);
        failure.map_or(Ok(report), Err)
    }

    // ----- admin -----

    /// `trovectl world protect`: defines a protected area (audited by the store as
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

    /// `trovectl world unprotect`: removes a protected area (audited as `world.unprotect`) and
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

    /// Stamps blocks into a loaded world, a blueprint for troved's `!stamp`: each of `cells` (at
    /// most [`MAX_STAMP_CELLS`]; the last block of a position named twice wins) goes through the
    /// guard as a player's edit would (inside the bounds, outside every protected area), and is
    /// refused inside any placed cornerstone, so a stamp only writes the world's own edits, which
    /// the next flush persists as any edit. One audit row, `world.stamp` with `actor` and `note`
    /// and the counts, is written before anything changes; if it cannot be, nothing does. The
    /// caller vouches for the actor: troved's chat commands act as the server with a note naming
    /// the account (docs/showcase.md, decisions).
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

    /// Places objects in a loaded world for an admin (a blueprint stamp's, troved's `!stamp`):
    /// each goes through the guard as a stamp's block does (inside the bounds, outside every
    /// protected area and every cornerstone) and needs a cell that holds air and no object, none
    /// named before it in `objects` included. The objects that pass are stored with `owner` and one
    /// audit row, `world.place_objects` with `actor`, `note` and the counts, in one transaction;
    /// when none passes the row is written alone. The caller vouches for the actor, as for
    /// [`Registry::admin_stamp`]. Every player of the world sees the objects.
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
            events.extend(instance.add_object(object.clone()));
            placed.push(object);
        }
        info!(world = %world, placed = placed.len(), refused, "objects placed for an admin");
        Ok(ObjectsPlaced {
            placed,
            refused,
            events,
        })
    }

    /// Removes objects of a loaded world for an admin (troved's `!pickup`, `!unstamp`, an admin's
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
        let counts = format!("{} removed, {missing} missing", present.len());
        let target = format!("world:{}", world.0);
        let note = note.map_or_else(|| counts.clone(), |note| format!("{note}; {counts}"));
        let record = AuditRecord {
            action: "world.remove_objects",
            target: Some(&target),
            note: Some(&note),
            ..AuditRecord::default()
        };
        store
            .objects()
            .remove_all(&present, Some((actor, &record)))?;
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

    /// `trovectl world reset`: discards every block edit and placed object of a world (audited as
    /// `world.reset`), unsaved edits included, and reverts the blocks and takes the objects away
    /// for the players in it. Protected areas and cornerstones stay.
    pub fn admin_reset(
        &mut self,
        store: &mut Store,
        actor: Actor,
        world: WorldId,
    ) -> Result<ResetOutcome, WorldError> {
        require_admin(actor, "world.reset")?;
        let removed = store.worlds().reset(actor, world)?;
        let events = self
            .instances
            .get_mut(&world)
            .map(|instance| {
                let mut events = instance.reset_edits();
                events.extend(instance.clear_objects());
                events
            })
            .unwrap_or_default();
        Ok(ResetOutcome {
            removed_chunks: removed.chunks,
            removed_objects: removed.objects,
            events,
        })
    }
}
