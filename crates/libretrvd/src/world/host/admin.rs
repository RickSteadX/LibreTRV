//! The world host's pass-throughs: the admin socket's operations, trvd's domain operations
//! without a wire binding (`crate::world::ops`), and the admin chat commands (`crate::chat`).
//!
//! An admin's `!stamp` reaches [`WorldHost::stamp`] and `!unstamp` [`WorldHost::unstamp`], written
//! through libretrv-world's guard as edits audited as the server ([`Registry::admin_stamp`]); `!spawn`
//! reaches [`WorldHost::spawn_objects`], whose mobs libretrv-world places and the host builds from
//! their prefabs ([`MobCatalog`]), activated [`protocol::ACTIVATION_DELAY`] later. The mobs live in
//! memory and do not survive a restart.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::blueprint::Blueprint;
use libretrv_content::kiwi::Cell;
use libretrv_store::{Aabb, AccountId, Actor, AreaId, ProtectedArea, Store, WorldId, WorldKind};
use libretrv_world::cornerstone_file::LotBuild;
use libretrv_world::data::MobId;
use libretrv_world::inventory::{ContainerKind, Inventory};
use libretrv_world::pads::{Pads, Station};
use libretrv_world::tower::{Difficulty, Portal, Tower};
use libretrv_world::worlds::{TierRefusal, ZoneLevel};
use libretrv_world::{
    Block, BlockPos, CornerstonePlacement, EditApplied, EntityId, FlushReport, GrantError,
    HeldChange, ItemStack, MobSeed, ObjectId, ObjectView, PlayerView, Position, Protection,
    SessionId, StampedCell, WorldError,
};
use tracing::{debug, error, warn};

use super::{BagCause, Delivery, HostedWorld, WorldHost, away, block_of, terraform};
use crate::admin::audit;
use crate::world::build;
use crate::world::content::MobCatalog;
use crate::world::stamp::{self, PlanError, QuarterTurn};

/// What [`WorldHost::place_dungeon`] returns: the world as it now is, the dungeon placed and the
/// world's ground.
type DungeonPlaced = (
    HostedWorld,
    Arc<libretrv_world::dungeons::PlacedDungeon>,
    Arc<libretrv_world::AdventureGround>,
);

/// Where a player stands, as `!where` reports it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Whereabouts {
    pub(crate) world: WorldId,
    /// The world's name (the store's, safe to show).
    pub(crate) name: String,
    pub(crate) position: Position,
    /// Players in the world, this one included.
    pub(crate) players: usize,
    /// Spawned mobs the world keeps.
    pub(crate) objects: usize,
    /// Its moves past its speed in this world (`motion`).
    pub(crate) strikes: u32,
}

/// Why spawned objects were not placed or removed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum ObjectRefusal {
    #[error("the player is not in a world")]
    NotInWorld,
    #[error("the world keeps {held} spawned objects, the most it keeps")]
    Full { held: usize },
    #[error("{mob} cannot be born from its prefab")]
    Unspawnable { mob: String },
    #[error("floor {floor}'s Titan cannot be born: the floor sets or its prefab are missing")]
    NoTitan { floor: usize },
}

/// A world's switch `!pvp` or `!protection` reports or sets ([`WorldHost::switch_command`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WorldSwitch {
    /// Whether every player can damage every other ([`WorldHost::pvp`]).
    Pvp,
    /// Whether the official protection holds ([`WorldHost::protection`]).
    Protection,
}

/// Why `!pvp` or `!protection` did not answer or switch.
#[derive(Debug, thiserror::Error)]
pub(crate) enum SwitchRefusal {
    #[error("the player is not in a world")]
    NotInWorld,
    #[error("the switch could not be stored: {0}")]
    Store(WorldError),
}

/// An admin's last blueprint stamp, kept for `!unstamp` ([`WorldHost::stamp`]).
#[derive(Debug, Clone)]
pub(super) struct LastStamp {
    world: WorldId,
    /// The blueprint's name as the admin gave it (it passed the chat command's name check).
    name: String,
    /// What each changed block held before.
    cells: Vec<StampedCell>,
    /// The objects it placed.
    objects: Vec<ObjectId>,
}

/// What a `!stamp` did ([`WorldHost::stamp`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stamped {
    /// Where the blueprint's model origin went.
    pub(crate) origin: [i32; 3],
    pub(crate) rotation: QuarterTurn,
    /// Blocks placed.
    pub(crate) changed: usize,
    /// Positions that held their block already.
    pub(crate) unchanged: usize,
    /// Blocks refused: protected, outside the world, or in a cornerstone.
    pub(crate) refused: usize,
    /// Anchor and marker voxels left out.
    pub(crate) skipped: usize,
    /// Voxels no block stands for.
    pub(crate) unmapped: usize,
    /// The blueprint's entities placed as objects.
    pub(crate) objects: usize,
    /// Its entities not placed: refused by the guard or on a taken cell, or naming no prefab.
    pub(crate) objects_left: usize,
    /// Players of the world who were sent the blocks, the admin included.
    pub(crate) players: usize,
}

/// What a `!unstamp` did ([`WorldHost::unstamp`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unstamped {
    /// The blueprint's name as the admin gave it.
    pub(crate) name: String,
    /// Blocks put back.
    pub(crate) restored: usize,
    /// Blocks changed since the stamp, left as they are.
    pub(crate) kept: usize,
    /// Earlier blocks the guard now refuses.
    pub(crate) refused: usize,
    /// The stamp's objects removed.
    pub(crate) objects: usize,
}

/// What a `!pickup` took ([`WorldHost::pickup`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PickedUp {
    /// The prefab the object was spawned from (the game's content path, safe to show).
    pub(crate) path: String,
    /// The cell it stood on.
    pub(crate) cell: [i32; 3],
}

/// Why `!pickup` took nothing.
#[derive(Debug, thiserror::Error)]
pub(crate) enum PickupRefusal {
    #[error("the player is not in a world")]
    NotInWorld,
    #[error("no placed object is within reach")]
    NothingNear,
    #[error("the world refused: {0}")]
    World(WorldError),
}

/// Why `!stamp` or `!unstamp` did nothing.
#[derive(Debug, thiserror::Error)]
pub(crate) enum StampRefusal {
    #[error("the player is not in a world")]
    NotInWorld,
    #[error("the blueprint has no blocks or objects to place")]
    Empty,
    #[error("the blueprint has {voxels} blocks to place, more than a stamp takes")]
    TooLarge { voxels: usize },
    #[error("the stamp would lie outside the coordinate range")]
    OutOfRange,
    #[error("there is no stamp to take back")]
    NothingToTakeBack,
    #[error("the world of the last stamp is not loaded")]
    NotLoaded,
    #[error("the world refused: {0}")]
    World(WorldError),
}

/// Why an admin's `world.place_object` placed nothing.
#[derive(Debug, thiserror::Error)]
pub(crate) enum PlaceRefusal {
    #[error("no placeable item places that object, and no object of that name is placed by one")]
    UnknownObject,
    #[error(
        "the cell is outside the world, protected, in a cornerstone, holds a block or an object, \
         or the world holds as many objects as it may"
    )]
    Refused,
    #[error("the world refused: {0}")]
    World(WorldError),
}

/// Mobs one `!spawn` placed.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ObjectsSpawned {
    pub(crate) world: WorldId,
    /// Each mob's entity id and position.
    pub(crate) entities: Vec<(u64, [f32; 3])>,
    /// The players who were sent them, the admin included: the activation goes to them.
    pub(crate) told: Vec<SessionId>,
}

impl WorldHost {
    /// Whether every player of `world` can damage every other: the switch libretrv-world holds in
    /// force for the world ([`Registry::set_pvp`]); off for a world not loaded.
    pub(crate) fn pvp(&self, world: WorldId) -> bool {
        self.registry
            .instance(world)
            .is_some_and(|instance| instance.world().pvp)
    }

    /// Turns PvP on or off for `world` ([`Registry::set_pvp`]): stored first (audited as
    /// `world.pvp` with `note`), then in force for the next hit. Returns whether it changed.
    pub(crate) fn set_pvp(
        &mut self,
        store: &mut Store,
        actor: Actor,
        world: WorldId,
        on: bool,
        note: Option<&str>,
    ) -> Result<bool, WorldError> {
        self.registry.set_pvp(store, actor, world, on, note)
    }

    /// `!pvp` or `!protection`: `switch` of `account`'s player's world, set to `on` when given,
    /// audited as the server with a note naming the account. Returns the world's name and its
    /// switch.
    pub(crate) fn switch_command(
        &mut self,
        store: &mut Store,
        account: AccountId,
        switch: WorldSwitch,
        on: Option<bool>,
    ) -> Result<(String, bool), SwitchRefusal> {
        let (world, _) = self.locate(account).ok_or(SwitchRefusal::NotInWorld)?;
        let name = self
            .registry
            .instance(world)
            .map(|instance| instance.world().name.clone())
            .ok_or(SwitchRefusal::NotInWorld)?;
        if let Some(on) = on {
            // The store's form for an account in the audit log.
            let note = format!("asked in chat by account:{}", account.0);
            let (actor, note) = (Actor::server(), Some(note.as_str()));
            match switch {
                WorldSwitch::Pvp => self.set_pvp(store, actor, world, on, note),
                WorldSwitch::Protection => self.set_protection(store, actor, world, on, note),
            }
            .map_err(SwitchRefusal::Store)?;
        }
        let state = match switch {
            WorldSwitch::Pvp => self.pvp(world),
            WorldSwitch::Protection => self.protection(world),
        };
        Ok((name, state))
    }

    /// The mob catalog that builds every birth the players are shown of `!spawn`'s mobs, at their
    /// birth and when a player enters later ([`MobCatalog::birth`]). Without one, as
    /// on content without the install's prefabs, no mob can be spawned.
    pub(crate) fn set_mobs(&mut self, mobs: Arc<MobCatalog>) {
        self.mobs = Some(mobs);
    }

    // spawned objects (admin chat commands)

    /// The world and position of `account`'s player, when it is in a world.
    fn locate(&self, account: AccountId) -> Option<(WorldId, Position)> {
        let session = self.session_of_account(account)?;
        let world = self.registry.world_of(session)?;
        let player = self.registry.instance(world)?.player(session)?;
        Some((world, player.position))
    }

    /// Where `account`'s player stands (`!where`).
    pub(crate) fn whereabouts(&self, account: AccountId) -> Option<Whereabouts> {
        let (world, position) = self.locate(account)?;
        let instance = self.registry.instance(world)?;
        Some(Whereabouts {
            world,
            name: instance.world().name.clone(),
            position,
            players: instance.player_count(),
            objects: instance.mob_count(),
            strikes: (self.session_of_account(account))
                .map_or(0, |session| self.move_strikes(session)),
        })
    }

    /// `!arrival`: the rooms of the run `account`'s player is in, and where it stands
    /// ([`Pads::mark`]).
    pub(crate) fn run_here(&self, account: AccountId) -> Option<(Arc<Pads>, [f32; 3])> {
        let (world, at) = self.locate(account)?;
        let pads = self.registry.instance(world)?.pads()?;
        Some((Arc::clone(pads), at.to_array()))
    }

    /// `!spawn`: `count` mobs `id` of `role` beside `account`'s player, as libretrv-world brings
    /// them into being ([`Registry::spawn_mobs`]), born as the mob catalog builds the birth
    /// ([`MobCatalog::birth`]), sent to every player of its world and to those who enter later.
    pub(crate) fn spawn_objects(
        &mut self,
        account: AccountId,
        id: MobId,
        count: usize,
        role: libretrv_world::mobs::MobRole,
    ) -> Result<ObjectsSpawned, ObjectRefusal> {
        let session = self
            .locate(account)
            .and_then(|_| self.session_of_account(account))
            .ok_or(ObjectRefusal::NotInWorld)?;
        let data = Arc::clone(&self.registry.content().data);
        let mob = data.mob(id);
        if !self
            .mobs
            .as_deref()
            .is_some_and(|mobs| mobs.prefab(id).is_ok())
        {
            return Err(ObjectRefusal::Unspawnable {
                mob: mob.name.clone(),
            });
        }
        // It moves over the blocks with its prefab's box and gravity, attacks as its prefab says
        // and, a boss, makes its moves (`libretrv_world::MobKind::of`). In an adventure world of a
        // tier, a mob of that tier (`libretrv_world::mobs::TierStats`, as the world's own are born);
        // elsewhere of level 0's, or of its prefab's own health where the roster asks (a piñata's).
        let level = self
            .registry
            .world_of(session)
            .and_then(|world| self.registry.instance(world))
            .and_then(libretrv_world::Instance::adventure_ground)
            .map(|ground| ground.world().tier.get());
        let content = self.registry.content();
        // A floor's Titan is born as `!titan` bears it, at Normal.
        let floors = &libretrv_world::tower::TowerData::builtin().floors;
        let titan = floors
            .iter()
            .position(|row| data.by_prefab(&row.titan) == Some(id))
            .and_then(|floor| content.titan_seed(floor + 1, Difficulty::Normal));
        let seed = match (titan, level, content.own_health(id)) {
            (Some((_, titan)), _, _) => titan,
            (None, Some(level), _) => content.mob_seed(id, level, role),
            (None, None, Some(own)) => content.mob_seed(id, 0, role).with_health(own),
            (None, None, None) => content.mob_seed(id, 0, role),
        };
        self.spawn_seeded(session, seed, count)
    }

    /// `!titan`: the Titan of the Shadow Tower's floor `floor` at `difficulty` beside `account`'s
    /// player, as libretrv-world seeds it ([`libretrv_world::WorldContent::titan_seed`]) at `health`
    /// percent of its most, born as [`WorldHost::spawn_objects`]'s are.
    pub(crate) fn spawn_titan(
        &mut self,
        account: AccountId,
        floor: usize,
        difficulty: Difficulty,
        health: u8,
    ) -> Result<ObjectsSpawned, ObjectRefusal> {
        let session = self
            .locate(account)
            .and_then(|_| self.session_of_account(account))
            .ok_or(ObjectRefusal::NotInWorld)?;
        let content = self.registry.content();
        let mobs = self.mobs.as_deref();
        let Some((_, mut seed)) = content
            .titan_seed(floor, difficulty)
            .filter(|(id, _)| mobs.is_some_and(|mobs| mobs.prefab(*id).is_ok()))
        else {
            return Err(ObjectRefusal::NoTitan { floor });
        };
        if health < 100 {
            seed.health = Some(seed.max_health * f64::from(health) / 100.0);
        }
        seed.marked = libretrv_world::tower::TowerData::builtin().titan_marker;
        self.spawn_seeded(session, seed, 1)
    }

    /// `count` mobs of `seed` beside the player of `session` ([`Registry::spawn_mobs`]), its
    /// players told.
    fn spawn_seeded(
        &mut self,
        session: SessionId,
        seed: MobSeed,
        count: usize,
    ) -> Result<ObjectsSpawned, ObjectRefusal> {
        let spawned = self
            .registry
            .spawn_mobs(session, seed, count, Instant::now())
            .map_err(|error| match error {
                WorldError::TooManyMobs { held, .. } => ObjectRefusal::Full { held },
                _ => ObjectRefusal::NotInWorld,
            })?;
        let entities = spawned
            .mobs
            .iter()
            .map(|view| (view.entity.0, view.position))
            .collect();
        self.route(spawned.events, None);
        Ok(ObjectsSpawned {
            world: spawned.world,
            entities,
            told: spawned.told,
        })
    }

    /// Sends the activation updates of the mobs `entities` of `world` to the players of `told`
    /// still there ([`Registry::activate_mobs`]). A mob despawned meanwhile gets none. Returns how
    /// many updates went out.
    pub(crate) fn activate_objects(
        &mut self,
        world: WorldId,
        entities: &[u64],
        told: &[SessionId],
    ) -> usize {
        let mobs: Vec<EntityId> = entities.iter().copied().map(EntityId).collect();
        let events = self.registry.activate_mobs(world, &mobs, told);
        let sent = events.len();
        self.route(events, None);
        sent
    }

    /// `!despawn`: every spawned mob of `account`'s world goes and its players are told
    /// ([`Registry::despawn_mobs`]); returns how many there were.
    pub(crate) fn despawn_objects(&mut self, account: AccountId) -> Result<usize, ObjectRefusal> {
        let session = self
            .locate(account)
            .and_then(|_| self.session_of_account(account))
            .ok_or(ObjectRefusal::NotInWorld)?;
        let removed = self
            .registry
            .despawn_mobs(session, Instant::now())
            .map_err(|_| ObjectRefusal::NotInWorld)?;
        self.route(removed.events, None);
        Ok(removed.removed)
    }

    /// `mob.kill`: the live mobs within `reach` of `account`'s player, or a dungeon's bosses
    /// alone, killed as its hits would ([`Registry::kill_mobs`]), its world's players told;
    /// returns its world and the mobs killed.
    pub(crate) fn kill_mobs(
        &mut self,
        account: AccountId,
        reach: f32,
        bosses: bool,
    ) -> Result<(WorldId, Vec<libretrv_world::KilledMob>), ObjectRefusal> {
        let (world, _) = self.locate(account).ok_or(ObjectRefusal::NotInWorld)?;
        let session = self
            .session_of_account(account)
            .ok_or(ObjectRefusal::NotInWorld)?;
        let killed = self
            .registry
            .kill_mobs(session, reach, bosses, Instant::now())
            .map_err(|_| ObjectRefusal::NotInWorld)?;
        self.route(killed.events, None);
        Ok((world, killed.killed))
    }

    // persistence

    /// The store thread's timer: writes the edits that are due, the players' class progress,
    /// their quest records ([`WorldHost::checkpoint_quests`]) and their counters.
    pub(crate) fn flush_due(&mut self, store: &mut Store, now: Instant) {
        if let Err(error) = self.registry.flush_due(store, now) {
            warn!(%error, "writing world edits failed; they stay pending");
        }
        self.write_progress(store, None);
        self.checkpoint_quests(store, Some(now));
        self.release_seats();
        self.flush_tallies(store, now);
    }

    /// Takes every player still here out of its world as its leave would, before a world
    /// thread's last write: what only a leave writes (boosts, bait, flask charges, adventure
    /// steps, a craft) is then written whatever became of the connections (`crate::store_actor`).
    pub(crate) fn leave_everyone(&mut self, store: &mut Store) {
        let sessions: Vec<SessionId> = self.members.keys().copied().collect();
        for session in sessions {
            self.leave(store, session);
        }
    }

    /// Writes everything unsaved (shutdown, and the `flush` operation).
    pub(crate) fn flush_all(&mut self, store: &mut Store) -> Result<FlushReport, WorldError> {
        self.write_progress(store, None);
        self.write_tallies(store, None);
        let report = self.registry.flush_all(store);
        self.release_seats();
        match &report {
            Ok(report) => debug!(
                chunks = report.chunks_written,
                cornerstones = report.cornerstones_saved,
                "world state written"
            ),
            Err(error) => error!(%error, "writing world state failed"),
        }
        report
    }

    /// Reads this thread's chests from the store again, after the admin's restat of stored gear
    /// changed its rows (`Registry::reload_chests`).
    pub(crate) fn reload_chests(&mut self, store: &mut Store) -> Result<(), WorldError> {
        self.registry.reload_chests(store)
    }

    // admin

    /// `world.create`: creates the world (audited with the admin), then loads it.
    pub(crate) fn create_world(
        &mut self,
        store: &mut Store,
        actor: Actor,
        name: &str,
        kind: WorldKind,
        seed: Option<i64>,
    ) -> Result<HostedWorld, WorldError> {
        let world = self
            .registry
            .admin_create_world(store, actor, name, kind, seed)?;
        let spawn = match self.registry.load(store, world.id) {
            Ok(()) => self
                .registry
                .instance(world.id)
                .map(|instance| block_of(instance.spawn())),
            Err(error) => {
                error!(world = %world.id, %error, "the new world cannot be loaded");
                None
            }
        };
        Ok(HostedWorld {
            dungeon_map: self.entry_dungeon_map(world.id),
            world,
            spawn,
            level: None,
            services: Vec::new(),
            map: None,
            pinnacle: None,
            terraformed: Vec::new(),
        })
    }

    /// `world.tp` within a world: `account`'s player gets `TeleportTo (at)`, as the recall's in the
    /// hub, and its client moves it there; the columns there follow at once
    /// ([`WorldHost::send_burst`]). `false` when it is in no world.
    pub(crate) fn teleport(&mut self, account: AccountId, at: [f32; 3]) -> bool {
        let Some(session) = self.session_of_account(account) else {
            return false;
        };
        let Some(entity) = self.members.get(&session).map(|member| member.entity.0) else {
            return false;
        };
        self.deliver_frame(
            session,
            vec![crate::protocol::teleport_to(entity, at)],
            Delivery::Reliable,
        );
        self.send_burst(session, at);
        true
    }

    /// A player's `/respawn` (crate::slash): a dead player respawns as `RequestImmediateRespawn`
    /// asks ([`WorldHost::respawn`]), a living one is taken to its world's spawn as
    /// [`WorldHost::teleport`] takes it. `false` when it is in no world.
    pub(crate) fn respawn_command(&mut self, account: AccountId) -> bool {
        let Some(session) = self.session_of_account(account) else {
            return false;
        };
        if self.registry.is_dead(session) {
            self.respawn(session);
            return true;
        }
        let spawn = (self.registry.world_of(session))
            .and_then(|world| self.registry.instance(world))
            .map(|instance| instance.spawn().to_array());
        spawn.is_some_and(|at| self.teleport(account, at))
    }

    /// An admin's `world.dungeon_place`: the kit `kit` (a kit's name, or `lair`, `recipe` or
    /// `dungeon` for one of that class in the biome's draw) placed in the adventure world `world`,
    /// which is loaded again at once. Returns it as it now is and the dungeon placed.
    ///
    /// # Errors
    ///
    /// [`WorldError::WorldBusy`] with players in it, [`WorldError::InvalidConfig`] for a world
    /// that is no adventure world of a tier, a kit unknown, or one that fits nowhere asked; the
    /// store's error.
    pub(crate) fn place_dungeon(
        &mut self,
        store: &mut Store,
        actor: Actor,
        world: WorldId,
        kit: &str,
        at: Option<[i32; 2]>,
    ) -> Result<DungeonPlaced, WorldError> {
        use libretrv_world::zones::Hex;
        let instance = self
            .registry
            .instance(world)
            .ok_or(WorldError::UnknownWorld(world))?;
        let ground = instance.adventure_ground().ok_or_else(|| {
            WorldError::InvalidConfig(format!("world {world} is no adventure world of a tier"))
        })?;
        if instance.player_count() > 0 {
            return Err(WorldError::WorldBusy {
                world,
                players: instance.player_count(),
            });
        }
        let known = matches!(kit, "lair" | "recipe" | "dungeon")
            || ground.kits().list().iter().any(|known| known.name == kit);
        if !known {
            return Err(WorldError::InvalidConfig(format!(
                "no dungeon kit is called {kit:?}; `trvctl world dungeon list` shows the kits in use"
            )));
        }
        let fits = |hex: Hex| {
            let mut placed = ground.placed_kits().clone();
            placed.insert(hex, kit.to_owned());
            let trial = (*ground).clone().with_placed(placed);
            !trial.dungeons_of(hex).is_empty()
        };
        let hex = match at {
            Some([x, z]) => {
                let hex = ground.layout().cell_at(x as f32 + 0.5, z as f32 + 0.5);
                if !fits(hex) {
                    return Err(WorldError::InvalidConfig(format!(
                        "{kit} does not fit in the hex at {x}, {z}: it lies in no biome's land, \
                         by the spawn, or the kit leaves its square or the world's height"
                    )));
                }
                hex
            }
            None => (2..=4)
                .flat_map(|ring| ground.spawn_hex().ring(ring))
                .find(|&hex| fits(hex))
                .ok_or_else(|| {
                    WorldError::InvalidConfig(format!("{kit} fits in no hex near the spawn"))
                })?,
        };
        store
            .worlds()
            .place_dungeon(actor, world, hex.q, hex.r, kit)?;
        self.registry.unload(store, world)?;
        let hosted = self.reload(store, world)?;
        let ground = self
            .registry
            .instance(world)
            .and_then(libretrv_world::Instance::adventure_ground)
            .ok_or(WorldError::UnknownWorld(world))?;
        let dungeon = ground.dungeons_of(hex).first().cloned().ok_or_else(|| {
            WorldError::InvalidConfig(format!("{kit} was stored but its world does not place it"))
        })?;
        Ok((hosted, dungeon, ground))
    }

    /// An admin's `world.regen` (`libretrv_world::Registry::admin_regenerate`): the adventure world
    /// `world`, with no player in it, made anew from `seed` and loaded again at once. Returns it as
    /// it now is and how many edited chunks went.
    ///
    /// # Errors
    ///
    /// The registry's refusal: players in it ([`WorldError::WorldBusy`]), not an adventure world,
    /// the store's error.
    pub(crate) fn regen_world(
        &mut self,
        store: &mut Store,
        actor: Actor,
        world: WorldId,
        seed: u32,
    ) -> Result<(HostedWorld, usize), WorldError> {
        let removed = self.registry.admin_regenerate(store, actor, world, seed)?;
        Ok((self.reload(store, world)?, removed.removed_chunks))
    }

    /// The world `world`, unloaded, loaded again at once with its entry's columns encoded: its
    /// row, spawn and map's dungeons as they now are.
    fn reload(&mut self, store: &mut Store, world: WorldId) -> Result<HostedWorld, WorldError> {
        self.registry.load(store, world)?;
        self.warm_adventure(world);
        let row = store
            .worlds()
            .get(world)?
            .ok_or(WorldError::UnknownWorld(world))?;
        let spawn = self
            .registry
            .instance(world)
            .map(|instance| block_of(instance.spawn()));
        Ok(HostedWorld {
            dungeon_map: self.entry_dungeon_map(world),
            world: row,
            spawn,
            level: None,
            services: Vec::new(),
            map: None,
            pinnacle: None,
            terraformed: Vec::new(),
        })
    }

    /// Whether `account`'s player may enter the adventure world of `tier` by its power rank
    /// ([`libretrv_world::Registry::tier_admission`]), asked before the atlas's join of a tier.
    pub(crate) fn tier_admission(
        &self,
        account: AccountId,
        tier: ZoneLevel,
    ) -> Result<(), TierRefusal> {
        let session = self
            .session_of_account(account)
            .ok_or(TierRefusal::NotInWorld)?;
        self.registry.tier_admission(session, tier)
    }

    /// A world change's visit to `tier` when trvd serves no live world of it: the newest the
    /// store holds for the tier unless it has expired at `now`, else one made from its recipe and
    /// `seed` ([`libretrv_world::Registry::tier_world`]).
    pub(crate) fn serve_tier_world(
        &mut self,
        store: &mut Store,
        tier: ZoneLevel,
        now: i64,
        seed: u32,
    ) -> Result<HostedWorld, WorldError> {
        let id = self.registry.tier_world(store, tier, now, seed)?;
        self.serve_made(store, id)
    }

    /// A world change's visit to the Sky Realm when trvd serves no live one: the newest the store
    /// holds unless it has expired at `now`, else one made from the sky recipe and `seed`
    /// ([`libretrv_world::Registry::sky_world`]).
    pub(crate) fn serve_sky_world(
        &mut self,
        store: &mut Store,
        now: i64,
        seed: u32,
    ) -> Result<HostedWorld, WorldError> {
        let id = self.registry.sky_world(store, now, seed)?;
        self.serve_made(store, id)
    }

    /// A world change's visit to the adventure2 world `key` of `level` when trvd serves no live
    /// one: the newest the store holds unless it has expired at `now`, else one made from its
    /// recipe and `seed` ([`libretrv_world::Registry::adventure2_world`]).
    pub(crate) fn serve_adventure2_world(
        &mut self,
        store: &mut Store,
        key: libretrv_world::worlds::WorldKey,
        level: libretrv_world::worlds::ZoneLevel,
        now: i64,
        seed: u32,
    ) -> Result<HostedWorld, WorldError> {
        let id = self
            .registry
            .adventure2_world(store, key, level, now, seed)?;
        self.serve_made(store, id)
    }

    /// A world made beside `beside`, the full live world of its kind, for the next player
    /// (`limits.world_players`, `crate::travel`): another hub, world of the tier or Sky Realm, from
    /// `seed`, ending once empty ([`libretrv_world::Registry::overflow_world`]).
    pub(crate) fn serve_overflow(
        &mut self,
        store: &mut Store,
        beside: WorldId,
        of: libretrv_world::Overflow,
        seed: u32,
    ) -> Result<HostedWorld, WorldError> {
        let id = self.registry.overflow_world(store, beside, of, seed)?;
        match of {
            libretrv_world::Overflow::Hub => self.hosted(store, id),
            _ => self.serve_made(store, id),
        }
    }

    /// Ends `world`, an overflow world, when it has no player
    /// ([`libretrv_world::Registry::end_overflow`]). Whether it ended.
    pub(crate) fn end_overflow(&mut self, store: &mut Store, world: WorldId) -> bool {
        let ended = self.registry.end_overflow(store, world);
        if ended {
            self.clocks.remove(&world);
            self.forget_challenge(world);
        }
        ended
    }

    /// At startup, before the worlds load: the overflow worlds of an earlier run deleted
    /// ([`libretrv_world::Registry::drop_overflow_worlds`]).
    pub(crate) fn drop_overflow_worlds(&mut self, store: &mut Store) {
        if let Err(error) = self.registry.drop_overflow_worlds(store) {
            warn!(%error, "the overflow worlds of an earlier run stay");
        }
    }

    /// A login's or a join's visit to a tutorial world when trvd serves none with room: the
    /// newest the store holds unless it has expired at `now` or `fresh` asks for another (the
    /// served one is full), else one made from the tutorial recipe and `seed`
    /// ([`libretrv_world::Registry::tutorial_world`]).
    pub(crate) fn serve_tutorial_world(
        &mut self,
        store: &mut Store,
        now: i64,
        seed: u32,
        fresh: bool,
    ) -> Result<HostedWorld, WorldError> {
        let id = self.registry.tutorial_world(store, now, seed, fresh)?;
        self.serve_made(store, id)
    }

    /// A command that names `world`, stopped idle ([`WorldHost::stop_idle`]), by its id (an
    /// admin's): the world loaded again from its rows and its keepsake, as its next visit loads
    /// it, unless it has expired at `now` ([`libretrv_world::Registry::load_stopped`]).
    pub(crate) fn serve_stopped(
        &mut self,
        store: &mut Store,
        world: WorldId,
        now: i64,
    ) -> Result<HostedWorld, WorldError> {
        self.registry.load_stopped(store, world, now)?;
        self.serve_made(store, world)
    }

    /// The loaded generated world `id`, its entry's columns encoded, with its map's dungeons.
    fn serve_made(&mut self, store: &mut Store, id: WorldId) -> Result<HostedWorld, WorldError> {
        let world = store
            .worlds()
            .get(id)?
            .ok_or(WorldError::UnknownWorld(id))?;
        self.warm_adventure(id);
        let spawn = self
            .registry
            .instance(id)
            .map(|instance| block_of(instance.spawn()));
        Ok(HostedWorld {
            dungeon_map: self.entry_dungeon_map(world.id),
            terraformed: terraform::terraformed_of(&self.registry, world.id),
            world,
            spawn,
            level: None,
            services: Vec::new(),
            map: None,
            pinnacle: None,
        })
    }

    /// A world made for one run of `pads`, its rooms, named after `label`
    /// ([`libretrv_world::Registry::open_run`]), loaded with its entry's columns encoded; its floor's
    /// zone level is `level`.
    pub(crate) fn serve_run(
        &mut self,
        store: &mut Store,
        pads: Pads,
        label: &str,
        level: Option<ZoneLevel>,
    ) -> Result<HostedWorld, WorldError> {
        let tower = self.tower.as_ref().map(|(tower, _)| tower.data());
        let pinnacle = tower.and_then(|tower| pads.pinnacle_zone(tower));
        let id = self.registry.open_run(store, pads, label)?;
        let hosted = self.hosted(store, id)?;
        Ok(HostedWorld {
            level,
            pinnacle,
            ..hosted
        })
    }

    /// The store's world `id`, loaded with its entry's columns encoded, as a world thread serves
    /// it (`crate::store_actor`): with `hub`, the hub logins go to.
    pub(crate) fn serve_world(
        &mut self,
        store: &mut Store,
        id: WorldId,
        hub: bool,
    ) -> Result<HostedWorld, WorldError> {
        self.registry.load(store, id)?;
        if hub {
            self.registry.set_hub(Some(id));
        }
        let hosted = self.hosted(store, id)?;
        Ok(HostedWorld {
            dungeon_map: self.entry_dungeon_map(id),
            ..hosted
        })
    }

    /// [`WorldHost::serve_new_hub`] on a world thread's host, the hub that has expired being
    /// `previous`, served on another thread.
    pub(crate) fn serve_hub_after(
        &mut self,
        store: &mut Store,
        previous: WorldId,
        now: i64,
    ) -> Result<Option<HostedWorld>, WorldError> {
        self.registry.set_hub(Some(previous));
        let made = self.serve_new_hub(store, now);
        if !matches!(made, Ok(Some(_))) {
            self.registry.set_hub(None);
        }
        made
    }

    /// The hub here is no longer the one logins go to: a fresh hub took over on another thread,
    /// and this one ends once its last player left ([`WorldHost::end_expired_worlds`]).
    pub(crate) fn retire_hub(&mut self, fresh: WorldId) {
        if self.registry.hub().is_some_and(|hub| hub != fresh) {
            self.registry.set_hub(None);
        }
    }

    /// Writes and unloads every loaded world: the store thread's host, once each world runs on a
    /// thread of its own. Returns those that would not unload.
    pub(crate) fn unload_all(&mut self, store: &mut Store) -> Vec<WorldId> {
        let loaded: Vec<WorldId> = self
            .registry
            .instances()
            .map(|instance| instance.world().id)
            .collect();
        let mut kept = Vec::new();
        for world in loaded {
            if let Err(error) = self.registry.unload(store, world) {
                warn!(world = %world, %error, "a world stays loaded on the store thread");
                kept.push(world);
            }
            self.clocks.remove(&world);
            self.forget_challenge(world);
        }
        kept
    }

    /// The Shadow Tower's lobby ([`libretrv_world::Registry::lobby_world`]), loaded with its entry's
    /// columns encoded.
    pub(crate) fn serve_lobby(&mut self, store: &mut Store) -> Result<HostedWorld, WorldError> {
        let id = self.registry.lobby_world(store)?;
        self.hosted(store, id)
    }

    /// The geode hub ([`libretrv_world::Registry::geode_world`]), loaded; its columns were
    /// encoded at the start (`crate::server`).
    pub(crate) fn serve_geode_hub(&mut self, store: &mut Store) -> Result<HostedWorld, WorldError> {
        if !self.serves_geode() {
            return Err(WorldError::InvalidConfig(
                "trvd serves no geode hub (world.geode_hub)".into(),
            ));
        }
        let id = self.registry.geode_world(store)?;
        self.hosted(store, id)
    }

    /// The world of the live club `club` ([`libretrv_world::Registry::club_world`]), loaded with its
    /// entry's columns encoded.
    pub(crate) fn serve_club_world(
        &mut self,
        store: &mut Store,
        club: libretrv_world::clubs::ClubId,
    ) -> Result<HostedWorld, WorldError> {
        let id = self.registry.club_world(store, club)?;
        self.hosted(store, id)
    }

    /// The club worlds that have had no player for `linger` at `now`, or whose club is gone,
    /// unloaded ([`libretrv_world::Registry::end_idle_clubs`]).
    pub(crate) fn end_idle_clubs(
        &mut self,
        store: &mut Store,
        now: Instant,
        linger: Duration,
    ) -> Vec<WorldId> {
        let ended = self.registry.end_idle_clubs(store, now, linger);
        for world in &ended {
            self.clocks.remove(world);
            self.forget_challenge(*world);
        }
        ended
    }

    /// Stops `world` found empty long enough when it can come back as it was
    /// ([`libretrv_world::Registry::stop_idle`]), its clock and challenge forgotten as an idle
    /// club's are; whether it stopped.
    pub(crate) fn stop_idle(&mut self, store: &mut Store, world: WorldId, now: Instant) -> bool {
        let stopped = self.registry.stop_idle(store, world, now);
        if stopped {
            self.clocks.remove(&world);
            self.forget_challenge(world);
        }
        stopped
    }

    /// A player is on its way into the club's world `world`: it gets a fresh linger
    /// ([`libretrv_world::Registry::keep_run`]).
    pub(crate) fn keep_club_world(&mut self, world: WorldId) {
        self.registry.keep_run(world);
    }

    /// A new hub when the hub has expired at the Unix second `now`
    /// ([`libretrv_world::Registry::renew_hub`]), loaded, as trvd serves it; `None` when the hub is
    /// live.
    pub(crate) fn serve_new_hub(
        &mut self,
        store: &mut Store,
        now: i64,
    ) -> Result<Option<HostedWorld>, WorldError> {
        match self.registry.renew_hub(store, now)? {
            Some(id) => self.hosted(store, id).map(Some),
            None => Ok(None),
        }
    }

    /// At startup, before the worlds load: a live hub that the renewals of old named "hub-2-2-…"
    /// takes its plain name back ([`libretrv_world::Registry::restore_hub_name`]).
    pub(crate) fn restore_hub_name(&mut self, store: &mut Store, now: i64) {
        if let Err(error) = self.registry.restore_hub_name(store, now) {
            warn!(%error, "the hub keeps its numbered name");
        }
    }

    /// How long a hub or an adventure world lives (`world.lifetime`;
    /// [`libretrv_world::RegistryOptions::world_lifetime`]); at startup the expired worlds are ended.
    pub(crate) fn set_world_lifetime(&mut self, lifetime: Option<std::time::Duration>) {
        self.registry.set_world_lifetime(lifetime);
    }

    /// The hubs and adventure worlds that have expired at the Unix second `now` and have no
    /// player, ended, but those of `in_use`, which a session is on its way to
    /// ([`libretrv_world::Registry::end_expired_worlds`]).
    pub(crate) fn end_expired_worlds(
        &mut self,
        store: &mut Store,
        now: i64,
        in_use: &BTreeSet<WorldId>,
    ) -> Vec<WorldId> {
        let ended = self.registry.end_expired_worlds(store, now, in_use);
        for world in &ended {
            self.clocks.remove(world);
            self.forget_challenge(*world);
        }
        ended
    }

    /// The loaded world `id`, its entry's columns encoded, as trvd serves it.
    pub(super) fn hosted(&self, store: &mut Store, id: WorldId) -> Result<HostedWorld, WorldError> {
        let world = store
            .worlds()
            .get(id)?
            .ok_or(WorldError::UnknownWorld(id))?;
        self.warm_adventure(id);
        let spawn = self
            .registry
            .instance(id)
            .map(|instance| block_of(instance.spawn()));
        Ok(HostedWorld {
            world,
            spawn,
            dungeon_map: None,
            level: None,
            services: self.club_services(id),
            map: None,
            pinnacle: None,
            terraformed: terraform::terraformed_of(&self.registry, id),
        })
    }

    /// Takes `count` of `prefab` from `account`'s player for opening a Shadow Tower run, as a
    /// craft takes an ingredient ([`Registry::take_prefab`]), the change told; whether it held
    /// them. With `back`, gives them back instead. A fee of the game's: not audited.
    pub(crate) fn charge(
        &mut self,
        store: &mut Store,
        account: AccountId,
        prefab: &str,
        count: u64,
        back: bool,
    ) -> bool {
        let starter = self.entry.starter_items();
        let changed = if back {
            let stack = libretrv_world::ItemStack::new(prefab, u32::try_from(count).unwrap_or(0));
            // A fee given back is no gain (`bag`).
            self.moved_by(BagCause::Moved, |host| {
                (host.registry).grant_items(store, account, &[stack], &starter)
            })
        } else {
            self.registry
                .take_prefab(store, account, prefab, count, &starter)
        };
        match changed {
            Ok(change) => {
                self.route(change.events, None);
                true
            }
            Err(error) => {
                debug!(%error, back, "no Shadow Tower fee");
                false
            }
        }
    }

    /// The run's worlds whose players have all been gone `linger` at `now`, ended
    /// ([`libretrv_world::Registry::end_idle_runs`]), and the stations open on them closed
    /// ([`libretrv_world::Registry::close_portals`]).
    pub(crate) fn end_idle_runs(
        &mut self,
        store: &mut Store,
        now: Instant,
        linger: Duration,
    ) -> Vec<WorldId> {
        let ended = self
            .registry
            .end_idle_runs(store, now, linger, WorldKind::Run);
        for world in &ended {
            self.clocks.remove(world);
            self.forget_challenge(*world);
        }
        let closed = self.registry.close_portals(store);
        self.route(closed, None);
        ended
    }

    /// The station at `cell` of the world `account`'s player is in, the lobby's or a run's
    /// Pinnacle's ([`Pads::station`]).
    pub(crate) fn tower_station(&self, account: AccountId, cell: BlockPos) -> Option<Station> {
        let (world, _) = self.locate(account)?;
        self.registry
            .instance(world)?
            .pads()?
            .station(cell)
            .cloned()
    }

    /// The station at `cell` of the world `account`'s player is in begins to open `portal`, its
    /// opener that player ([`libretrv_world::Registry::begin_portal`]): that world, `None` when it
    /// has no station there or the station is open or opening.
    pub(crate) fn begin_portal(
        &mut self,
        account: AccountId,
        cell: BlockPos,
        portal: Portal,
    ) -> Option<WorldId> {
        let session = self.session_of_account(account)?;
        let (_, opener) = self.shown_owner(account)?;
        let portal = Portal { opener, ..portal };
        self.registry.begin_portal(session, cell, portal)
    }

    /// The station opening at `cell` of `world` opens on the run `run`, its object `open` shown
    /// to every player there; without a run it is closed again
    /// ([`libretrv_world::Registry::open_portal`]).
    pub(crate) fn open_portal(
        &mut self,
        store: &mut Store,
        world: WorldId,
        cell: BlockPos,
        run: Option<WorldId>,
        open: &str,
    ) {
        let events = self.registry.open_portal(store, world, cell, run, open);
        self.route(events, None);
    }

    /// The run of the open station at `cell` that `account`'s player goes into, and whether it
    /// does: a member, or while it has fewer than `party` ([`libretrv_world::Registry::join_portal`]).
    pub(crate) fn join_portal(
        &mut self,
        account: AccountId,
        cell: BlockPos,
        party: usize,
    ) -> Option<(WorldId, bool)> {
        let session = self.session_of_account(account)?;
        self.registry.join_portal(session, cell, account, party)
    }

    /// `/kick` of `account` from the run's world `run` by its opener `opener`
    /// ([`libretrv_world::Registry::drop_member`]): `None` when no portal of this thread opens on
    /// it, `Some(false)` when another opened it.
    pub(crate) fn drop_run_member(
        &mut self,
        run: WorldId,
        opener: &str,
        account: AccountId,
    ) -> Option<bool> {
        self.registry.drop_member(run, opener, account)
    }

    /// A player goes into the run's world `run`, served here, through a portal of the lobby's
    /// host ([`libretrv_world::Registry::keep_run`]).
    pub(crate) fn keep_run(&mut self, run: WorldId) {
        self.registry.keep_run(run);
    }

    /// The closed station of `tower` nearest `account`'s player in the lobby within the dungeons'
    /// interact reach, and its difficulty (`!floor`, [`crate::tower::floor_line`]).
    pub(crate) fn station_near(
        &self,
        account: AccountId,
        tower: &Tower,
    ) -> Option<(BlockPos, Difficulty)> {
        let (world, at) = self.locate(account)?;
        let instance = self.registry.instance(world)?;
        let reach = self
            .registry
            .content()
            .data
            .tuning()
            .dungeons
            .interact_reach;
        let lobby = instance.world().kind == WorldKind::TowerLobby;
        let stations = tower.stations().iter();
        let closed = stations.filter(|station| self.registry.portal(world, station.cell).is_none());
        let near = closed.map(|station| (station, away(station.cell, at)));
        let near = near.filter(|(_, away)| lobby && *away <= reach);
        let (station, _) = near.min_by(|a, b| a.1.total_cmp(&b.1))?;
        Some((station.cell, tower.portal(&station.open)?))
    }

    /// `world.create --tier`: creates the adventure world of `tier` from its recipe and `seed`
    /// (audited with the admin), then loads it ([`libretrv_world::Registry::admin_create_tier_world`]).
    pub(crate) fn create_tier_world(
        &mut self,
        store: &mut Store,
        actor: Actor,
        tier: ZoneLevel,
        seed: Option<u32>,
    ) -> Result<HostedWorld, WorldError> {
        let world = self
            .registry
            .admin_create_tier_world(store, actor, tier, seed)?;
        let spawn = match self.registry.load(store, world.id) {
            Ok(()) => {
                self.warm_adventure(world.id);
                self.registry
                    .instance(world.id)
                    .map(|instance| block_of(instance.spawn()))
            }
            Err(error) => {
                error!(world = %world.id, %error, "the new world cannot be loaded");
                None
            }
        };
        Ok(HostedWorld {
            dungeon_map: self.entry_dungeon_map(world.id),
            world,
            spawn,
            level: None,
            services: Vec::new(),
            map: None,
            pinnacle: None,
            terraformed: Vec::new(),
        })
    }

    /// `world.protect`: defines the area and enforces it at once on a loaded world.
    pub(crate) fn protect(
        &mut self,
        store: &mut Store,
        actor: Actor,
        world: WorldId,
        bounds: Aabb,
        label: Option<&str>,
    ) -> Result<AreaId, WorldError> {
        self.registry
            .admin_protect(store, actor, world, bounds, label)
    }

    /// `world.unprotect`: removes the area and lifts it at once on a loaded world.
    pub(crate) fn unprotect(
        &mut self,
        store: &mut Store,
        actor: Actor,
        area: AreaId,
    ) -> Result<ProtectedArea, WorldError> {
        self.registry.admin_unprotect(store, actor, area)
    }

    /// `world.reset`: discards every edit, the unsaved ones in memory included, so the next flush
    /// writes nothing back, and every placed object, which its players see go. Returns the number
    /// of edit cells and of objects the store discarded.
    pub(crate) fn reset(
        &mut self,
        store: &mut Store,
        actor: Actor,
        world: WorldId,
    ) -> Result<(usize, usize), WorldError> {
        let outcome = self.registry.admin_reset(store, actor, world)?;
        self.route(outcome.events, None);
        Ok((outcome.removed_chunks, outcome.removed_objects))
    }

    // domain operations without a wire binding

    /// A block edit by the player of `session` (the host's module docs).
    pub(crate) fn edit_block(
        &mut self,
        session: SessionId,
        pos: BlockPos,
        block: Block,
    ) -> Result<EditApplied, WorldError> {
        let applied = self.registry.edit_block(session, pos, block)?;
        self.route(applied.events.clone(), None);
        Ok(applied)
    }

    /// The player's claim of the plot `plot` (its message's, the `plots` module); its build
    /// rises with the ticks. Its fixtures and upkeep entities go out joined
    /// ([`WorldHost::route_joined`]).
    pub(crate) fn claim_plot(
        &mut self,
        store: &mut Store,
        session: SessionId,
        plot: EntityId,
    ) -> Result<CornerstonePlacement, WorldError> {
        let placement = self
            .registry
            .claim_plot(store, session, plot, Instant::now())?;
        self.route_joined(placement.events.clone());
        Ok(placement)
    }

    /// Saves an admin's build as a new revision of `account`'s slot
    /// ([`libretrv_world::Registry::import_cornerstone`]); returns the slot and the revision.
    pub(crate) fn import_cornerstone(
        &mut self,
        store: &mut Store,
        actor: Actor,
        account: AccountId,
        slot: Option<u8>,
        build: &LotBuild,
        note: &str,
    ) -> Result<(u8, u32), WorldError> {
        self.registry
            .import_cornerstone(store, actor, account, slot, build, note)
    }

    /// Moves every time of `account`'s standing garden `hours` back, audited by `actor`; returns
    /// how many plants it holds ([`libretrv_world::Registry::age_garden`]).
    pub(crate) fn age_garden(
        &mut self,
        store: &mut Store,
        actor: Actor,
        account: AccountId,
        hours: u32,
    ) -> Result<usize, WorldError> {
        let plants = self
            .registry
            .age_garden(account, i64::from(hours) * 3_600_000)?;
        let note = format!("{hours} h back, {plants} plants");
        super::progress::audit_progress(store, actor, "garden.age", account, &note);
        Ok(plants)
    }

    /// Picks the player's cornerstone up (saving it first if it changed), its fixtures and upkeep
    /// entities taken away joined ([`WorldHost::route_joined`]). Only the host's tests pick one
    /// up this way; libretrv-world picks it up itself when its owner leaves.
    #[cfg(test)]
    pub(crate) fn remove_cornerstone(
        &mut self,
        store: &mut Store,
        session: SessionId,
    ) -> Result<libretrv_world::CornerstoneRemoval, WorldError> {
        let removal = self.registry.remove_cornerstone(store, session)?;
        self.route_joined(removal.events.clone());
        Ok(removal)
    }

    /// The protected areas a loaded world enforces right now.
    pub(crate) fn live_areas(&self, world: WorldId) -> Option<Vec<Protection>> {
        self.registry
            .instance(world)
            .map(|instance| instance.protected_areas().to_vec())
    }

    /// The players of a loaded world.
    pub(crate) fn players(&self, world: WorldId) -> Vec<PlayerView> {
        self.registry
            .instance(world)
            .map(|instance| instance.players().map(|(_, view)| view).collect())
            .unwrap_or_default()
    }

    // block edits (crate::world::build)

    /// Gives `stacks` to `account`'s player, all of them or nothing (`inventory.grant`,
    /// `gear.grant`, `gem.grant`, `!give`; [`Registry::grant_items`]): a player in a world gets
    /// the slots that changed at once and the others of its world those of the containers they
    /// are shown; an account in no world has them stored, beside its starter items when it is
    /// new (`HubEntry::starter_items`). Audited after the change as `action` by `actor`,
    /// naming the account and, in `note`, what was given.
    pub(crate) fn grant_items(
        &mut self,
        store: &mut Store,
        actor: Actor,
        action: &str,
        account: AccountId,
        stacks: &[ItemStack],
        note: &str,
    ) -> Result<HeldChange, GrantError> {
        let starter = self.entry.starter_items();
        // An admin's grant is no play (`bag`).
        let change = self.moved_by(BagCause::Moved, |host| {
            (host.registry).grant_items(store, account, stacks, &starter)
        })?;
        self.route(change.events.clone(), None);
        audit_items(store, actor, action, account, note);
        Ok(change)
    }

    /// Drops `stacks` as loot for `account`'s player at `now` ([`Registry::grant_loot`], `!drop`):
    /// [`DROP_AHEAD`] blocks ahead of it, its cubes collecting themselves or waiting for its
    /// `Loot` as libretrv-world decides, counted as no play; every player of its world is told.
    /// Audited as [`WorldHost::grant_items`] is, under `inventory.drop`, when anything fell.
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownSession`] when the account's player is in no world.
    pub(crate) fn drop_items(
        &mut self,
        store: &mut Store,
        actor: Actor,
        account: AccountId,
        stacks: Vec<ItemStack>,
        note: &str,
        now: Instant,
    ) -> Result<libretrv_world::LootOutcome, WorldError> {
        let session = self
            .session_of_account(account)
            .ok_or(WorldError::UnknownSession(SessionId(0)))?;
        let world = self
            .registry
            .world_of(session)
            .ok_or(WorldError::UnknownSession(session))?;
        let (position, yaw) = self
            .registry
            .instance(world)
            .and_then(|instance| instance.player(session))
            .map(|player| (player.position, player.rotation.yaw))
            .ok_or(WorldError::UnknownSession(session))?;
        let at = libretrv_world::Position::new(
            position.x + DROP_AHEAD * yaw.sin(),
            position.y + 0.5,
            position.z + DROP_AHEAD * yaw.cos(),
        );
        let outcome = self.registry.grant_loot(
            world,
            libretrv_world::LootDrop {
                owner: session,
                at,
                items: stacks,
            },
            now,
        )?;
        self.route(outcome.events.clone(), None);
        if !(outcome.cubes.is_empty() && outcome.waiting.is_empty()) {
            audit_items(store, actor, "inventory.drop", account, note);
        }
        Ok(outcome)
    }

    /// Takes `count` of the item in slot `at` of `kind` from `account`'s player, its whole stack
    /// without `count` (`inventory.remove`; [`Registry::take_items`]), told and stored as
    /// [`WorldHost::grant_items`] does, and audited the same way; a gem's bar follows as at the gem
    /// window's removal ([`WorldHost::follow_gems`]), and a held weapon's picked use is cancelled
    /// as at an unequip ([`WorldHost::follow_weapon`]), since its client cancels its own at the
    /// removal and sends no end (OBSERVED, rig 2).
    pub(crate) fn take_items(
        &mut self,
        store: &mut Store,
        actor: Actor,
        account: AccountId,
        kind: ContainerKind,
        at: usize,
        count: Option<u32>,
    ) -> Result<HeldChange, GrantError> {
        let starter = self.entry.starter_items();
        let count = match count {
            Some(count) => count,
            None => self
                .registry
                .held_items(store, account, &starter)?
                .container(kind)
                .and_then(|container| container.get(at))
                .map_or(0, |slot| slot.count),
        };
        let session = self.session_of_account(account);
        let gems = session.filter(|_| kind == ContainerKind::Gems);
        let before = gems.and_then(|session| Some((session, self.before_gems(store, session)?)));
        let weapon = session.and_then(|session| self.picked_weapon(session));
        // An admin's take is no use (`bag`).
        let change = self.moved_by(BagCause::Moved, |host| {
            (host.registry).take_items(store, account, kind, at, count, &starter)
        })?;
        self.route(change.events.clone(), None);
        if let Some((session, before)) = before {
            self.follow_gems(store, session, before);
        }
        if let Some(session) = session {
            self.follow_weapon(store, session, weapon);
        }
        let note = format!("{count} from slot {at} of container {}", kind.index());
        audit_items(store, actor, "inventory.remove", account, &note);
        Ok(change)
    }

    /// A GM's `clear<tab>inventorynoconfirm` (`crate::slash`): every stack of `kinds` taken
    /// from `account`'s player for good, told and stored as [`WorldHost::take_items`] does, and
    /// audited once as `inventory.clear` by the server naming the account. Returns how many stacks
    /// went.
    pub(crate) fn clear_containers(
        &mut self,
        store: &mut Store,
        account: AccountId,
        kinds: &[ContainerKind],
    ) -> Result<u32, GrantError> {
        let starter = self.entry.starter_items();
        let held = self.registry.held_items(store, account, &starter)?;
        let slots: Vec<(ContainerKind, usize, u32)> = (held.items())
            .filter(|(kind, _, _)| kinds.contains(kind))
            .map(|(kind, at, slot)| (kind, at, slot.count))
            .collect();
        let mut cleared = 0_u32;
        for (kind, at, count) in slots {
            // An admin's clear is no use (`bag`).
            let change = self.moved_by(BagCause::Moved, |host| {
                (host.registry).take_items(store, account, kind, at, count, &starter)
            })?;
            self.route(change.events, None);
            cleared += 1;
        }
        let kinds: Vec<String> = kinds.iter().map(|kind| kind.index().to_string()).collect();
        let note = format!("{cleared} stacks of containers {}", kinds.join(", "));
        audit_items(store, Actor::server(), "inventory.clear", account, &note);
        Ok(cleared)
    }

    /// What `account`'s player holds (`inventory.list`; [`Registry::held_items`]) and whether it
    /// is in a world.
    pub(crate) fn held_items(
        &mut self,
        store: &mut Store,
        account: AccountId,
    ) -> Result<(Inventory, bool), WorldError> {
        let starter = self.entry.starter_items();
        let online = self.session_of_account(account).is_some();
        Ok((self.registry.held_items(store, account, &starter)?, online))
    }

    /// `!pickup`: the placed object nearest `account`'s player within [`build::BUILD_REACH`] of
    /// its feet is taken away, whoever placed it, audited as the server naming the account
    /// ([`Registry::admin_remove_objects`]). The inventory is not credited (the host's module
    /// docs).
    pub(crate) fn pickup(
        &mut self,
        store: &mut Store,
        account: AccountId,
    ) -> Result<PickedUp, PickupRefusal> {
        let (world, at) = self.locate(account).ok_or(PickupRefusal::NotInWorld)?;
        let at = [at.x, at.y, at.z];
        let instance = self
            .registry
            .instance(world)
            .ok_or(PickupRefusal::NotInWorld)?;
        let away = |object: &ObjectView| {
            let pos = object.cell.to_array();
            (0..3)
                .map(|i| {
                    let d = f64::from(pos[i]) + 0.5 - f64::from(at[i]);
                    d * d
                })
                .sum::<f64>()
        };
        let nearest = instance
            .objects()
            .filter(|object| build::within_reach(at, object.cell.to_array()))
            .min_by(|a, b| away(a).total_cmp(&away(b)).then(a.id.cmp(&b.id)))
            .cloned()
            .ok_or(PickupRefusal::NothingNear)?;
        // The store's form for an account in the audit log.
        let note = format!("picked up in chat by account:{}", account.0);
        let removed = self
            .registry
            .admin_remove_objects(store, Actor::server(), world, &[nearest.id], Some(&note))
            .map_err(PickupRefusal::World)?;
        self.registry.forget_wear(world, nearest.cell);
        self.route(removed.events, None);
        Ok(PickedUp {
            path: nearest.path,
            cell: nearest.cell.to_array(),
        })
    }

    /// `!probe`: a block change of one cell, `cell`, 2 blocks in front of the player of `account`
    /// and 1 above its feet, to that player alone (to see a cell the override lists carry in game,
    /// [`protocol::override_lists`]). Returns where, `None` when the player is not in a world.
    pub(crate) fn probe(&mut self, account: AccountId, cell: Cell) -> Option<[i32; 3]> {
        let session = self.session_of_account(account)?;
        let world = self.registry.world_of(session)?;
        let view = self.registry.instance(world)?.player(session)?;
        let (at, yaw) = (view.position, f64::from(view.rotation.yaw));
        // INFERRED: yaw 0 faces +z and grows towards +x (as `object_place`).
        let x = (f64::from(at.x) + 2.0 * yaw.sin()).floor();
        let z = (f64::from(at.z) + 2.0 * yaw.cos()).floor();
        let y = f64::from(at.y).floor() + 1.0;
        // Inside the world's bounds, so far inside the `i32` range (`as` saturates anyway).
        let pos = [x as i32, y as i32, z as i32];
        for change in build::block_changes([(pos, cell)]) {
            self.send_map(session, vec![change], Delivery::Reliable);
        }
        Some(pos)
    }

    // objects an admin places

    /// `world.place_object`: the object `prefab` names, a placeable item's object or the object
    /// itself, placed on `cell` of the loaded `world` as the server's, turned by `rotation`
    /// quarter turns, through the guard a stamp's objects pass and audited the same way
    /// ([`Registry::admin_place_objects`], `world.place_objects` with `actor`); every player of
    /// the world is shown it. For what the game's own placement rules refuse a player: a
    /// community chest is not placed on public worlds (FACT, its item's 0x64 field 4, bit 2,
    /// `$PlaceableNotOnPublicWorlds`), so it can be tested in the hub.
    pub(crate) fn place_object_for_admin(
        &mut self,
        store: &mut Store,
        actor: Actor,
        world: WorldId,
        prefab: &str,
        cell: [i32; 3],
        rotation: u8,
    ) -> Result<ObjectView, PlaceRefusal> {
        let objects = &self.registry.content().objects;
        let spawn = objects
            .item(prefab)
            .map(|item| item.spawn.clone())
            .or_else(|| objects.spawned(prefab).map(str::to_owned))
            .ok_or(PlaceRefusal::UnknownObject)?;
        let [x, y, z] = cell;
        let spec = libretrv_world::ObjectSpec {
            path: spawn,
            cell: BlockPos::new(x, y, z),
            rotation,
        };
        let note = format!("{} at {x}, {y}, {z}", spec.path);
        let placed = self
            .registry
            .admin_place_objects(store, actor, world, &[spec], None, Some(&note))
            .map_err(PlaceRefusal::World)?;
        self.route(placed.events, None);
        let object = placed
            .placed
            .into_iter()
            .next()
            .ok_or(PlaceRefusal::Refused)?;
        self.registry.forget_wear(world, object.cell);
        debug!(world = %world, object = %object.id, "object placed for an admin");
        Ok(object)
    }

    // blueprint stamps (crate::world::stamp)

    /// `!stamp`: `blueprint`, named `name`, stamped at the feet of `account`'s player, turned by
    /// `rotation` or else with the player's facing, in front of it ([`stamp`] module docs).
    /// libretrv-world places the blocks through its guard, audited as the server with a note naming
    /// the blueprint, where it went and the account ([`Registry::admin_stamp`]); every player of
    /// the world gets the block changes on its map-data connection. The blueprint's entities whose
    /// prefab `spawnable` accepts (the install has it) become objects of the server through the
    /// same guard ([`Registry::admin_place_objects`], audited the same way) and are shown to every
    /// player. The stamp is kept, in memory only, as the admin's last for [`WorldHost::unstamp`].
    pub(crate) fn stamp(
        &mut self,
        store: &mut Store,
        account: AccountId,
        name: &str,
        blueprint: &Blueprint,
        rotation: Option<QuarterTurn>,
        spawnable: &dyn Fn(&str) -> bool,
    ) -> Result<Stamped, StampRefusal> {
        let session = self
            .session_of_account(account)
            .ok_or(StampRefusal::NotInWorld)?;
        let world = self
            .registry
            .world_of(session)
            .ok_or(StampRefusal::NotInWorld)?;
        let view = self
            .registry
            .instance(world)
            .and_then(|instance| instance.player(session))
            .ok_or(StampRefusal::NotInWorld)?;
        let facing = QuarterTurn::of_yaw(view.rotation.yaw);
        let rotation = rotation.unwrap_or(facing);
        let extent = stamp::turned_extent(blueprint, rotation).ok_or(StampRefusal::Empty)?;
        let origin = stamp::front_origin(block_of(view.position), facing, extent)
            .ok_or(StampRefusal::OutOfRange)?;
        let mut plan =
            stamp::plan_stamp(blueprint, origin, rotation, &self.registry.content().blocks)
                .map_err(|error| match error {
                    PlanError::TooLarge { voxels } => StampRefusal::TooLarge { voxels },
                    PlanError::OutOfRange => StampRefusal::OutOfRange,
                })?;
        plan.objects.retain(|object| spawnable(&object.path));
        if plan.cells.is_empty() && plan.objects.is_empty() {
            return Err(StampRefusal::Empty);
        }
        let [x, y, z] = origin;
        // The store's form for an account in the audit log.
        let note = format!(
            "{name} at {x}, {y}, {z} turned {}; asked in chat by account:{}",
            rotation.degrees(),
            account.0
        );
        let outcome = self
            .registry
            .admin_stamp(store, Actor::server(), world, &plan.cells, Some(&note))
            .map_err(StampRefusal::World)?;
        for cell in &outcome.previous {
            self.registry.forget_wear(world, cell.pos);
        }
        let players = outcome.events.len();
        self.route(outcome.events, None);
        // The blueprint's entities as the server's objects, through the same guard.
        let objects = if plan.objects.is_empty() {
            Vec::new()
        } else {
            match self.registry.admin_place_objects(
                store,
                Actor::server(),
                world,
                &plan.objects,
                None,
                Some(&note),
            ) {
                Ok(placed) => {
                    self.route(placed.events, None);
                    placed.placed.iter().map(|object| object.id).collect()
                }
                Err(error) => {
                    warn!(%error, "the stamp's objects could not be placed; its blocks stay");
                    Vec::new()
                }
            }
        };
        debug!(
            account = %account,
            stand_ins = plan.stand_ins,
            unmapped = plan.unmapped,
            entities = plan.entities,
            objects = objects.len(),
            "blueprint stamp planned and placed"
        );
        let objects_placed = objects.len();
        if !outcome.previous.is_empty() || !objects.is_empty() {
            self.stamps.insert(
                account,
                LastStamp {
                    world,
                    name: name.to_owned(),
                    cells: outcome.previous,
                    objects,
                },
            );
        }
        Ok(Stamped {
            origin,
            rotation,
            changed: outcome.changed,
            unchanged: outcome.unchanged,
            refused: outcome.refused,
            skipped: plan.skipped,
            unmapped: plan.unmapped,
            objects: objects_placed,
            objects_left: plan.entities - objects_placed,
            players,
        })
    }

    /// `!unstamp`: takes back the last stamp of `account` ([`Registry::admin_unstamp`]), audited
    /// like the stamp, and shows every player of its world the blocks as they are now: the
    /// entry's own map cells where the terrain shows again. The stamp is forgotten unless the
    /// world refused.
    pub(crate) fn unstamp(
        &mut self,
        store: &mut Store,
        account: AccountId,
    ) -> Result<Unstamped, StampRefusal> {
        let last = self
            .stamps
            .remove(&account)
            .ok_or(StampRefusal::NothingToTakeBack)?;
        if self.registry.instance(last.world).is_none() {
            self.stamps.insert(account, last);
            return Err(StampRefusal::NotLoaded);
        }
        let note = format!(
            "{} taken back; asked in chat by account:{}",
            last.name, account.0
        );
        match self.registry.admin_unstamp(
            store,
            Actor::server(),
            last.world,
            &last.cells,
            Some(&note),
        ) {
            Ok(outcome) => {
                for cell in &last.cells {
                    self.registry.forget_wear(last.world, cell.pos);
                }
                self.route(outcome.events, None);
                let objects = if last.objects.is_empty() {
                    0
                } else {
                    match self.registry.admin_remove_objects(
                        store,
                        Actor::server(),
                        last.world,
                        &last.objects,
                        Some(&note),
                    ) {
                        Ok(removed) => {
                            let count = removed.removed.len();
                            self.route(removed.events, None);
                            count
                        }
                        Err(error) => {
                            warn!(%error, "the stamp's objects could not be removed");
                            0
                        }
                    }
                };
                Ok(Unstamped {
                    name: last.name,
                    restored: outcome.restored,
                    kept: outcome.kept,
                    refused: outcome.refused,
                    objects,
                })
            }
            Err(error) => {
                self.stamps.insert(account, last);
                Err(StampRefusal::World(error))
            }
        }
    }
}

/// How far ahead of a player `!drop` drops its loot, in blocks (ours: within [`libretrv_world::loot::LOOT_REACH`]).
pub(crate) const DROP_AHEAD: f32 = 3.0;

/// Writes the audit row of a change of `account`'s items, after the change ([`audit`]).
fn audit_items(store: &mut Store, actor: Actor, action: &str, account: AccountId, note: &str) {
    let target = format!("account:{}", account.0);
    if let Err(error) = audit(store, actor, action, &target, note) {
        error!(%error, action, "the audit row of an item change could not be written");
    }
}
