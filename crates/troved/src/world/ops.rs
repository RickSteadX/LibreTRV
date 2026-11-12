//! World operations troved can carry out without a wire message for them: block edits,
//! cornerstones and trove-world's own world change stay domain-only here until spikes S7b and S7c
//! find their messages (docs/flows.md section 8), plus a few reads of the live world state. The
//! world change the client takes is `crate::travel`'s (docs/flows.md section 7).
//!
//! Each operation runs trove-world's own path through the world host on the store thread, with
//! the same checks, persistence and replication events a client message will trigger (events
//! without a wire form are dropped, as `world::host::WorldHost::encode` lists). The wire binding
//! then only decodes a message into one of these calls and encodes its result. Until then tests
//! and tools use them through [`crate::RunningServer::world_ops`]. Players are named by local
//! account id, worlds by local world id.

use trove_codec::RawMessage;
use trove_store::{AccountId, Store, WorldId};
use trove_world::{
    Block, BlockPos, ClassId, CornerstonePlacement, CornerstoneRemoval, EditApplied, EntityId,
    FlushReport, PlayerView, Protection, SessionId, TransferDecision, WorldError, WorldTarget,
};

use std::sync::Arc;

use crate::server::Shared;
use crate::store_actor::WorldHandle;
use crate::world::host::{Delivery, WorldHost};

/// Why a world operation did not happen.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum WorldOpError {
    /// The account has no player in a world.
    #[error("account {0} has no player in a world")]
    NotInWorld(i64),
    /// trove-world refused or failed (an edit in a protected area, a store error, ...).
    #[error(transparent)]
    World(#[from] WorldError),
    /// troved is shutting down.
    #[error("troved is shutting down")]
    Gone,
}

/// A player's current class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerClass {
    /// trove-world's class id.
    pub class: ClassId,
    /// The class file stem, e.g. `gunslinger`.
    pub key: String,
    /// The number the client uses for it ([`crate::world::classes::ClassNumbering`]), if any.
    pub wire: Option<i64>,
}

/// A handle on the world operations of a running server. Cheap to clone.
#[derive(Clone)]
pub struct WorldOps {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for WorldOps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WorldOps")
    }
}

impl WorldOps {
    pub(crate) fn new(shared: Arc<Shared>) -> Self {
        Self { shared }
    }

    async fn on<T, F>(host: WorldHandle, job: F) -> Result<T, WorldOpError>
    where
        F: FnOnce(&mut Store, &mut WorldHost) -> Result<T, WorldOpError> + Send + 'static,
        T: Send + 'static,
    {
        host.call_world(job).await.map_err(|_| WorldOpError::Gone)?
    }

    /// Runs `job` on the thread of the served world `world`, else on the store thread's host.
    async fn world<T, F>(&self, world: i64, job: F) -> Result<T, WorldOpError>
    where
        F: FnOnce(&mut Store, &mut WorldHost) -> Result<T, WorldOpError> + Send + 'static,
        T: Send + 'static,
    {
        let host = self.shared.worlds.get(WorldId(world)).map_or_else(
            || self.shared.store.clone().into(),
            |instance| instance.host.clone(),
        );
        Self::on(host, job).await
    }

    async fn as_player<T, F>(&self, account: i64, job: F) -> Result<T, WorldOpError>
    where
        F: FnOnce(&mut Store, &mut WorldHost, SessionId) -> Result<T, WorldError> + Send + 'static,
        T: Send + 'static,
    {
        let host = self.shared.host_of(AccountId(account));
        Self::on(host, move |store, host| {
            let session = host
                .session_of_account(AccountId(account))
                .ok_or(WorldOpError::NotInWorld(account))?;
            Ok(job(store, host, session)?)
        })
        .await
    }

    /// Sends `message` on the map-data connection of the player of `account`, after its entry's
    /// map data and anything queued before it (for tests and tools, ahead of the world's own map
    /// messages).
    ///
    /// # Errors
    ///
    /// [`WorldOpError`] when the account has no player in a world.
    pub async fn send_map(&self, account: i64, message: RawMessage) -> Result<(), WorldOpError> {
        self.as_player(account, move |_, host, session| {
            host.send_map(session, vec![message], Delivery::Reliable);
            Ok(())
        })
        .await
    }

    /// A block edit by the player of `account` in its world (refused outside the bounds, in a
    /// protected area, in a plot's column outside its owner's band, or for a block not in the
    /// palette).
    ///
    /// # Errors
    ///
    /// [`WorldOpError`]; a refused edit is [`WorldError::EditRejected`].
    pub async fn edit_block(
        &self,
        account: i64,
        pos: BlockPos,
        block: Block,
    ) -> Result<EditApplied, WorldOpError> {
        self.as_player(account, move |_, host, session| {
            host.edit_block(session, pos, block)
        })
        .await
    }

    /// The player's claim of the plot `plot`: its cornerstone is placed there with its latest
    /// save, moved there when it stood on another plot.
    ///
    /// # Errors
    ///
    /// [`WorldOpError`].
    pub async fn claim_plot(
        &self,
        account: i64,
        plot: EntityId,
    ) -> Result<CornerstonePlacement, WorldOpError> {
        self.as_player(account, move |store, host, session| {
            host.claim_plot(store, session, plot)
        })
        .await
    }

    /// Saves the player's placed cornerstone (over its claim's revision once it has one); returns
    /// its number.
    ///
    /// # Errors
    ///
    /// [`WorldOpError`].
    pub async fn save_cornerstone(&self, account: i64) -> Result<u32, WorldOpError> {
        self.as_player(account, move |store, host, session| {
            host.save_cornerstone(store, session)
        })
        .await
    }

    /// Picks the player's cornerstone up, saving it first if it changed.
    ///
    /// # Errors
    ///
    /// [`WorldOpError`].
    pub async fn remove_cornerstone(
        &self,
        account: i64,
    ) -> Result<CornerstoneRemoval, WorldOpError> {
        self.as_player(account, move |store, host, session| {
            host.remove_cornerstone(store, session)
        })
        .await
    }

    /// Where a world change would send the player (the target is loaded; nothing moves until
    /// the wire flow exists, S7c).
    ///
    /// # Errors
    ///
    /// [`WorldOpError`].
    pub async fn request_world_change(
        &self,
        account: i64,
        target: WorldTarget,
    ) -> Result<TransferDecision, WorldOpError> {
        self.as_player(account, move |store, host, session| {
            host.request_world_change(store, session, &target)
        })
        .await
    }

    /// The block visible at `pos` in a loaded world; `None` when the world is not loaded.
    ///
    /// # Errors
    ///
    /// [`WorldOpError::Gone`].
    pub async fn block_at(&self, world: i64, pos: BlockPos) -> Result<Option<Block>, WorldOpError> {
        self.world(world, move |_, host| {
            Ok(host
                .registry()
                .instance(WorldId(world))
                .map(|instance| instance.block_at(pos)))
        })
        .await
    }

    /// The protected areas a loaded world enforces right now; `None` when it is not loaded.
    ///
    /// # Errors
    ///
    /// [`WorldOpError::Gone`].
    pub async fn protected_areas(
        &self,
        world: i64,
    ) -> Result<Option<Vec<Protection>>, WorldOpError> {
        self.world(world, move |_, host| Ok(host.live_areas(WorldId(world))))
            .await
    }

    /// The players of a loaded world.
    ///
    /// # Errors
    ///
    /// [`WorldOpError::Gone`].
    pub async fn players(&self, world: i64) -> Result<Vec<PlayerView>, WorldOpError> {
        self.world(world, move |_, host| Ok(host.players(WorldId(world))))
            .await
    }

    /// The current class of the player of `account`.
    ///
    /// # Errors
    ///
    /// [`WorldOpError::NotInWorld`] or [`WorldOpError::Gone`].
    pub async fn class_of(&self, account: i64) -> Result<PlayerClass, WorldOpError> {
        let host = self.shared.host_of(AccountId(account));
        Self::on(host, move |_, host| {
            let not_in_world = WorldOpError::NotInWorld(account);
            let session = host
                .session_of_account(AccountId(account))
                .ok_or(WorldOpError::NotInWorld(account))?;
            let registry = host.registry();
            let class = registry
                .world_of(session)
                .and_then(|world| registry.instance(world))
                .and_then(|instance| instance.player(session))
                .ok_or(not_in_world)?
                .class;
            let key = registry
                .content()
                .classes
                .get(class)
                .map(|entry| entry.key.clone())
                .unwrap_or_default();
            Ok(PlayerClass {
                class,
                key,
                wire: host.classes().wire(class),
            })
        })
        .await
    }

    /// Writes every unsaved world change now (edits, placed cornerstones), as shutdown does.
    ///
    /// # Errors
    ///
    /// [`WorldOpError`].
    pub async fn flush(&self) -> Result<FlushReport, WorldOpError> {
        let mut total = FlushReport::default();
        let mut hosts = self.shared.worlds.hosts();
        // The store thread's host too, when the worlds have threads of their own.
        if self.shared.threads.threaded() {
            hosts.push(self.shared.store.clone().into());
        }
        for host in hosts {
            let report = Self::on(host, |store, host| Ok(host.flush_all(store)?)).await?;
            total.chunks_written += report.chunks_written;
            total.cornerstones_saved += report.cornerstones_saved;
            total.items_written += report.items_written;
        }
        Ok(total)
    }
}
