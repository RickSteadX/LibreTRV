//! Each served world on a thread of its own (the owner, 2026-11-12: "dedicate its own thread for
//! each world"), so that a crowded world holds up no other.
//!
//! A world thread (`troved-world-<n>`, [`crate::store_actor`]) has a connection of its own to the
//! database, which WAL lets read while another writes, and a world host that holds its world
//! alone, made from the same [`HostRecipe`] as every other. A world is made or loaded on the
//! thread that runs it ([`WorldThreads::make`]); the world connections send its jobs and
//! movement there ([`crate::world::Instance::host`]). The store thread keeps a host of its own for
//! what concerns no served world: an account in none, and the worlds' rows. With the store in
//! memory, which has no second connection, every world runs on the store thread, in one host, as
//! before.
//!
//! A player that changes world leaves its old world on that world's thread and joins the new one
//! on another, so the join waits for the leave: the account's [`Seats`] seat is taken at the join
//! and given back once the leave ran, its writes done, and the next join reads what it wrote.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::OwnedMutexGuard;
use tracing::info;
use trove_store::{AccountId, Store};
use trove_world::WorldError;

use crate::net::lock;
use crate::store_actor::{StoreActor, StoreHandle, WorldHandle};
use crate::world::host::{HostRecipe, HostedWorld, WorldHost};

/// How long a join waits for the account's leave of its last world ([`Seats`]); past it the
/// join is refused as one of an account already in a world (ours).
pub(crate) const SEAT_WAIT: Duration = Duration::from_secs(10);

/// How worlds get their threads.
pub(crate) struct WorldThreads {
    /// The database file each world thread opens; `None` for a store in memory.
    path: Option<PathBuf>,
    recipe: HostRecipe,
    next: AtomicU64,
}

/// One world's thread: where its jobs go, and its actor, which [`WorldThread::shutdown`] stops.
pub(crate) struct WorldThread {
    pub(crate) host: WorldHandle,
    actor: Option<StoreActor>,
}

impl WorldThread {
    /// A world on the store thread, with the store in memory.
    pub(crate) fn on_store(store: &StoreHandle) -> Self {
        Self {
            host: store.clone().into(),
            actor: None,
        }
    }

    /// Finishes the thread's queue, writes its world and closes its connection; nothing for a
    /// world on the store thread.
    pub(crate) async fn shutdown(self) {
        if let Some(actor) = self.actor {
            actor.shutdown().await;
        }
    }
}

/// A world could not be made or loaded on a thread.
#[derive(Debug, thiserror::Error)]
pub(crate) enum MakeError {
    #[error("its thread: {0}")]
    Thread(String),
    #[error(transparent)]
    World(#[from] WorldError),
}

impl WorldThreads {
    pub(crate) fn new(path: Option<PathBuf>, recipe: HostRecipe) -> Self {
        Self {
            path,
            recipe,
            next: AtomicU64::new(0),
        }
    }

    /// Whether each world has a thread of its own (the store is a file).
    pub(crate) fn threaded(&self) -> bool {
        self.path.is_some()
    }

    /// The columns of ground waiting for the ground threads.
    pub(crate) fn ground_queued(&self) -> u64 {
        let pool = self.recipe.adventure.pool.as_ref();
        pool.map_or(0, |pool| pool.queued() as u64)
    }

    /// Runs `make` on the host of a new world thread, which then runs the world it made or
    /// loaded; with the store in memory, on the store thread's host instead.
    pub(crate) async fn make<F>(
        &self,
        store: &StoreHandle,
        make: F,
    ) -> Result<(HostedWorld, WorldThread), MakeError>
    where
        F: FnOnce(&mut Store, &mut WorldHost) -> Result<HostedWorld, WorldError> + Send + 'static,
    {
        let Some(path) = self.path.clone() else {
            let hosted = store
                .call_host(make)
                .await
                .map_err(|gone| MakeError::Thread(gone.to_string()))??;
            return Ok((hosted, WorldThread::on_store(store)));
        };
        let n = self.next.fetch_add(1, Ordering::Relaxed);
        let opened = tokio::task::spawn_blocking(move || Store::open(path))
            .await
            .map_err(|error| MakeError::Thread(error.to_string()))?
            .map_err(WorldError::from)?;
        let actor = StoreActor::spawn_world(opened, n)
            .map_err(|error| MakeError::Thread(error.to_string()))?;
        let handle = actor.handle();
        let recipe = self.recipe.clone();
        let made = handle
            .start_worlds(move |store| {
                let mut host = recipe.build(store)?;
                let hosted = make(store, &mut host)?;
                Ok::<_, WorldError>((host, hosted))
            })
            .await;
        match made {
            Ok(Ok(hosted)) => {
                info!(world = %hosted.world.id, thread = n, "the world runs on troved-world-{n}");
                let thread = WorldThread {
                    host: handle.into(),
                    actor: Some(actor),
                };
                Ok((hosted, thread))
            }
            Ok(Err(error)) => {
                actor.shutdown().await;
                Err(error.into())
            }
            Err(gone) => {
                actor.shutdown().await;
                Err(MakeError::Thread(gone.to_string()))
            }
        }
    }
}

/// Each account's seat in the worlds (module docs): taken at its player's join, given back once
/// its leave of that world ran.
#[derive(Default)]
pub(crate) struct Seats(Mutex<HashMap<AccountId, Arc<tokio::sync::Mutex<()>>>>);

impl Seats {
    /// `account`'s seat, once its last leave ran; `None` past `wait`.
    pub(crate) async fn take(
        &self,
        account: AccountId,
        wait: Duration,
    ) -> Option<OwnedMutexGuard<()>> {
        let seat = Arc::clone(lock(&self.0).entry(account).or_default());
        tokio::time::timeout(wait, seat.lock_owned()).await.ok()
    }
}
