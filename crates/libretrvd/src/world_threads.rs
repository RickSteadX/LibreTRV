//! Each served world on a thread of its own, so that a crowded world holds up no other.
//!
//! A world thread (`trvd-world-<n>`, [`crate::store_actor`]) has a connection of its own to the
//! database, which WAL lets read while another writes, and a world host that holds its world
//! alone, made from the same [`HostRecipe`] as every other. A world is made or loaded on the
//! thread that runs it ([`WorldThreads::make`]); the world connections send its jobs and
//! movement there ([`crate::world::Instance::host`]). The store thread keeps a host of its own for
//! what concerns no served world: an account in none, and the worlds' rows. With the store in
//! memory, which has no second connection, every world runs on the store thread, in one host.
//!
//! A player that changes world leaves its old world on that world's thread and joins the new one
//! on another, so the join waits for the leave: the account's [`Seats`] seat is taken at the join
//! and given back once the leave ran, its writes done, and the next join reads what it wrote. A
//! write the leave could not do goes with the seat to the store thread's host, which gives the
//! seat back once it is written (`crate::world::host`'s `unsaved` module).
//!
//! The world connections run no checkpoint of their own: a commit past 1,000 pages of WAL would
//! first copy them into the database file on the world's thread, tens of milliseconds on an SD
//! card. A connection of [`serve_checkpoints`] copies them back passively instead, off every
//! world's thread; the store thread's connection keeps its own.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use libretrv_store::{AccountId, Store};
use libretrv_world::{SessionId, WorldError};
use tokio::sync::OwnedMutexGuard;
use tracing::{debug, info, warn};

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
    /// What each new world thread's host is built from; a reload changes it (`crate::reload`).
    recipe: std::sync::Mutex<HostRecipe>,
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

/// How often [`serve_checkpoints`] copies the WAL back into the database file.
const CHECKPOINT_EVERY: Duration = Duration::from_secs(30);

/// The world connections' checkpoints (module docs): every [`CHECKPOINT_EVERY`] until trvd stops,
/// on a connection of its own to the database at `path`.
pub(crate) fn serve_checkpoints(shared: &crate::server::Shared, path: PathBuf) {
    let stop = shared.shutdown.clone();
    shared.tracker.spawn(async move {
        let opened = tokio::task::spawn_blocking(move || Store::open(path)).await;
        let Ok(Ok(mut store)) = opened else {
            warn!("the checkpoint connection did not open; the world connections' WAL grows");
            return;
        };
        loop {
            tokio::select! {
                () = stop.cancelled() => break,
                () = tokio::time::sleep(CHECKPOINT_EVERY) => {}
            }
            let done = tokio::task::spawn_blocking(move || {
                let done = store.checkpoint();
                (store, done)
            });
            let Ok((back, done)) = done.await else {
                break;
            };
            store = back;
            match done {
                Ok((frames, copied)) => debug!(frames, copied, "the WAL was checkpointed"),
                Err(error) => warn!(%error, "a WAL checkpoint failed; the next one tries again"),
            }
        }
    });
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
            recipe: std::sync::Mutex::new(recipe),
            next: AtomicU64::new(0),
        }
    }

    /// Whether each world has a thread of its own (the store is a file).
    pub(crate) fn threaded(&self) -> bool {
        self.path.is_some()
    }

    /// The columns of ground waiting for the ground threads.
    pub(crate) fn ground_queued(&self) -> u64 {
        let recipe = self.recipe();
        let pool = recipe.adventure.pool.as_ref();
        pool.map_or(0, |pool| pool.queued() as u64)
    }

    fn recipe(&self) -> std::sync::MutexGuard<'_, HostRecipe> {
        self.recipe
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Changes what the world threads made from now on are built from (`crate::reload`).
    pub(crate) fn edit_recipe(&self, edit: impl FnOnce(&mut HostRecipe)) {
        edit(&mut self.recipe());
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
        let opened = tokio::task::spawn_blocking(move || {
            let store = Store::open(path)?;
            store.stop_auto_checkpoints()?;
            Ok::<_, libretrv_store::StoreError>(store)
        })
        .await
        .map_err(|error| MakeError::Thread(error.to_string()))?
        .map_err(WorldError::from)?;
        let actor = StoreActor::spawn_world(opened, n)
            .map_err(|error| MakeError::Thread(error.to_string()))?;
        let handle = actor.handle();
        let recipe = self.recipe().clone();
        let made = handle
            .start_worlds(move |store| {
                let mut host = recipe.build(store)?;
                let hosted = make(store, &mut host)?;
                Ok::<_, WorldError>((host, hosted))
            })
            .await;
        match made {
            Ok(Ok(hosted)) => {
                info!(world = %hosted.world.id, thread = n, "the world runs on trvd-world-{n}");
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

/// The job that takes `session`'s player, of `account`, out of its world on the world's thread
/// (module docs): `seat` goes back once the leave ran, or, with what the leave could not write,
/// to the host of `store_thread`, which gives it back once that is written.
pub(crate) fn leave_job(
    store_thread: WorldHandle,
    session: SessionId,
    account: AccountId,
    seat: Option<SeatGuard>,
) -> impl FnOnce(&mut Store, &mut WorldHost) + Send + 'static {
    move |store, world| {
        world.leave(store, session);
        let Some(unsaved) = world.hand_over(account) else {
            return drop(seat);
        };
        if !store_thread.post_world(move |store, host| host.carry(store, unsaved, seat)) {
            warn!(%account, "the store thread is gone; what the leave could not write is lost");
        }
    }
}

/// Each account's seat in the worlds (module docs): taken at its player's join, given back once
/// its leave of that world ran.
#[derive(Default)]
pub(crate) struct Seats(Mutex<HashMap<AccountId, Arc<tokio::sync::Mutex<()>>>>);

/// An account's seat, held.
pub(crate) type SeatGuard = OwnedMutexGuard<()>;

impl Seats {
    /// `account`'s seat, once its last leave ran; `None` past `wait`.
    pub(crate) async fn take(&self, account: AccountId, wait: Duration) -> Option<SeatGuard> {
        let seat = Arc::clone(lock(&self.0).entry(account).or_default());
        tokio::time::timeout(wait, seat.lock_owned()).await.ok()
    }
}
