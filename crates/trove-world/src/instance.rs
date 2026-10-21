//! A world instance: one hub or adventure world with its players, terrain, persisted edits,
//! placed objects, protected areas and placed cornerstones.
//!
//! Instances are created and changed only through [`crate::Registry`], which keeps the invariants
//! that span instances (a session or an account is in one world at a time; one cornerstone per
//! account). troved reads instances through [`crate::Registry::instance`], for example to stream
//! [`Instance::chunk_blocks`].
//!
//! The block visible at a position is, in order: air outside the world's bounds, a placed
//! cornerstone's edit, a persisted world edit, the generated terrain. A placed object occupies the
//! cell it stands on, which holds air ([`crate::objects`]).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::sync::Arc;
use std::time::Instant;

use tracing::{debug, info, trace, warn};
use trove_store::{
    Aabb, AccountId, AreaId, ObjectId, ProtectedArea, Store, World, WorldId, WorldKind,
};

use crate::block::Block;
use crate::class::ClassId;
use crate::content::WorldContent;
use crate::cornerstone::{CornerstoneGeometry, CornerstoneView, PlacedCornerstone};
use crate::edits::{EditLayer, FlushPolicy};
use crate::error::{CornerstoneRejection, EditRejection, RejectReason, WorldError};
use crate::events::{BlockChange, EntityId, Outgoing, PlayerView, SessionId, WorldEvent};
use crate::geom::{BlockPos, ChunkGeometry, ChunkPos, Position, Rotation};
use crate::guard::{self, BlockPermit, EditTarget, Protection, Rules, VolumePermit};
use crate::objects::{self, MAX_WORLD_OBJECTS, ObjectSpec, ObjectView};
use crate::provisional;
use crate::terrain::TerrainGenerator;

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

/// A player in an instance.
#[derive(Clone, Debug)]
pub(crate) struct Player {
    pub(crate) entity: EntityId,
    pub(crate) account: AccountId,
    pub(crate) name: Option<String>,
    pub(crate) class: ClassId,
    pub(crate) position: Position,
    pub(crate) rotation: Rotation,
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
    /// The entity id the host chose ([`crate::PlayerSeed::entity`]), else the instance's next.
    pub(crate) entity: Option<EntityId>,
}

/// The result of an accepted block edit.
#[derive(Clone, Debug, PartialEq)]
pub struct EditApplied {
    /// The change, or `None` when the position already held the block.
    pub change: Option<BlockChange>,
    /// Where the edit is recorded.
    pub target: EditTarget,
    /// [`WorldEvent::BlocksChanged`] for every other player of the instance.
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
    /// Placed objects, by id, and the cell each occupies.
    objects: BTreeMap<ObjectId, ObjectView>,
    object_cells: HashMap<BlockPos, ObjectId>,
    players: BTreeMap<SessionId, Player>,
    /// Unordered pairs (smaller session first) of players within the interest radius.
    in_range: BTreeSet<(SessionId, SessionId)>,
    next_entity: u64,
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
            .finish_non_exhaustive()
    }
}

fn pair(a: SessionId, b: SessionId) -> (SessionId, SessionId) {
    if a <= b { (a, b) } else { (b, a) }
}

impl Instance {
    /// Loads a world's protected areas, persisted edits and placed objects.
    pub(crate) fn open(
        store: &mut Store,
        world: World,
        config: InstanceConfig,
        generator: Box<dyn TerrainGenerator>,
        content: Arc<WorldContent>,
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
        let profile = generator.profile_id();
        if let Some(stored) = &world.profile_id
            && *stored != profile
        {
            warn!(
                world = %world.id,
                stored = %stored,
                current = %profile,
                "world was created with other terrain settings; stored edits now sit on different terrain"
            );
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
            next_entity: provisional::FIRST_ENTITY_ID,
        })
    }

    // ----- reads -----

    /// The world's id.
    pub fn id(&self) -> WorldId {
        self.world.id
    }

    /// The world's store row.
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

    fn to_all(&self, event: &WorldEvent) -> Vec<Outgoing> {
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
        if self.next_entity == u64::MAX {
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
            // and the instance's own ids continue above it, so the two sources cannot collide.
            Some(entity) => {
                if entity.0 < provisional::FIRST_ENTITY_ID
                    || self.players.values().any(|player| player.entity == entity)
                {
                    return Err(WorldError::EntityInUse { world, entity });
                }
                self.next_entity = self.next_entity.max(entity.0.saturating_add(1));
                entity
            }
            None => {
                let entity = EntityId(self.next_entity);
                self.next_entity = self
                    .next_entity
                    .checked_add(1)
                    .ok_or(WorldError::EntityIdsExhausted(world))?;
                entity
            }
        };

        let player = Player {
            entity,
            account: arrival.account,
            name: arrival.name,
            class: arrival.class,
            position: self.generator.spawn(),
            rotation: Rotation::default(),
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
        events.extend(
            self.objects
                .values()
                .map(|object| Outgoing::new(session, WorldEvent::ObjectPlaced(object.clone()))),
        );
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
        self.players.insert(session, player);
        Ok(events)
    }

    /// Removes a player and tells the others. `None` when the session is not here.
    pub(crate) fn remove_player(&mut self, session: SessionId) -> Option<(Player, Vec<Outgoing>)> {
        let player = self.players.remove(&session)?;
        self.in_range.retain(|&(a, b)| a != session && b != session);
        let events = self.to_all(&WorldEvent::PlayerDespawned {
            entity: player.entity,
        });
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
        trace!(world = %self.world.id, session = %session, "player moved");
        Ok(events)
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

    /// Shows a placed object (stored already) to everyone present.
    pub(crate) fn add_object(&mut self, object: ObjectView) -> Vec<Outgoing> {
        debug!(world = %self.world.id, object = %object.id, cell = %object.cell, "object placed");
        self.object_cells.insert(object.cell, object.id);
        let events = self.to_all(&WorldEvent::ObjectPlaced(object.clone()));
        self.objects.insert(object.id, object);
        events
    }

    /// Takes a placed object (removed from the store already) away for everyone present.
    pub(crate) fn take_object(&mut self, id: ObjectId) -> Option<(ObjectView, Vec<Outgoing>)> {
        let object = self.objects.remove(&id)?;
        self.object_cells.remove(&object.cell);
        debug!(world = %self.world.id, object = %id, "object removed");
        let events = self.to_all(&WorldEvent::ObjectRemoved {
            id,
            cell: object.cell,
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

    pub(crate) fn add_area(&mut self, area: Protection) {
        self.areas.push(area);
    }

    pub(crate) fn remove_area(&mut self, id: AreaId) -> bool {
        let before = self.areas.len();
        self.areas.retain(|area| area.id != id);
        self.areas.len() != before
    }

    pub(crate) fn flush(&mut self, store: &mut Store) -> Result<usize, WorldError> {
        self.edits.flush(store, self.world.id, &self.content.blocks)
    }

    pub(crate) fn flush_due(
        &mut self,
        store: &mut Store,
        now: Instant,
    ) -> Result<usize, WorldError> {
        self.edits.flush_due(
            store,
            self.world.id,
            &self.content.blocks,
            &self.config.flush,
            now,
        )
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
