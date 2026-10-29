//! The store and the worlds on their own thread, so database work and world logic never block
//! the async runtime.
//!
//! [`StoreActor`] owns the one [`Store`] (trove-store's ownership rule: a single connection,
//! never used concurrently) and, once [`StoreHandle::start_worlds`] ran, the [`WorldHost`] with
//! trove-world's registry, on a dedicated OS thread. It runs what it is sent one at a time, in
//! order:
//!
//! - jobs a caller awaits ([`StoreHandle::call`] for the store, [`StoreHandle::call_world`] for
//!   the worlds); a caller that stops waiting does not cancel its job, so a write that was sent
//!   always finishes;
//! - jobs nobody awaits ([`StoreHandle::post_world`], a player leaving);
//! - movement ticks ([`StoreHandle::post_tick`]), bounded per session by the caller
//!   ([`crate::world::host::TickGate`]).
//!
//! Every queued item is either awaited by its sender (one per connection or admin request) or one
//! of a session's bounded ticks, so the queue stays small whatever the clients do. Between items,
//! and at least every [`FLUSH_TICK`], the thread writes the world edits that are due
//! (`Registry::flush_due`), and every [`trove_world::mobs::TICK`] it runs trove-world's tick
//! (`WorldHost::think`, which calls `Registry::tick`: the mobs think, players heal, worn blocks
//! regrow). [`StoreActor::shutdown`] runs everything already queued, writes every unsaved world
//! change (`Registry::flush_all`), then closes the database (SQLite checkpoints the WAL on close).

use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use tokio::sync::oneshot;
use tracing::{debug, error};
use trove_store::Store;
use trove_world::mobs::TICK as THINK_PERIOD;

use crate::world::host::{Tick, WorldHost};

/// How often the store thread writes the world edits that are due, at the latest.
pub(crate) const FLUSH_TICK: Duration = Duration::from_secs(1);

/// What the store thread owns.
pub(crate) struct Core {
    pub(crate) store: Store,
    pub(crate) world: Option<WorldHost>,
}

type Job = Box<dyn FnOnce(&mut Core) + Send>;

enum Msg {
    Job(Job),
    Tick(Tick),
    Stop,
}

/// The store is closed (troved is shutting down), its thread died, or the worlds are not set up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the store is not available (troved is shutting down)")]
pub(crate) struct StoreGone;

/// Sends work to the store thread. Cheap to clone.
#[derive(Clone)]
pub(crate) struct StoreHandle {
    tx: mpsc::Sender<Msg>,
}

impl fmt::Debug for StoreHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StoreHandle")
    }
}

impl StoreHandle {
    /// Runs `job` with the whole of the thread's state and returns its result.
    pub(crate) async fn call_core<T, F>(&self, job: F) -> Result<T, StoreGone>
    where
        F: FnOnce(&mut Core) -> T + Send + 'static,
        T: Send + 'static,
    {
        let (reply_tx, reply_rx) = oneshot::channel();
        let job: Job = Box::new(move |core| {
            let _ = reply_tx.send(job(core));
        });
        self.tx.send(Msg::Job(job)).map_err(|_| StoreGone)?;
        reply_rx.await.map_err(|_| StoreGone)
    }

    /// Runs `job` on the store and returns its result.
    pub(crate) async fn call<T, F>(&self, job: F) -> Result<T, StoreGone>
    where
        F: FnOnce(&mut Store) -> T + Send + 'static,
        T: Send + 'static,
    {
        self.call_core(move |core| job(&mut core.store)).await
    }

    /// Runs `job` on the worlds (with the store they write) and returns its result.
    /// [`StoreGone`] as well before [`StoreHandle::start_worlds`].
    pub(crate) async fn call_world<T, F>(&self, job: F) -> Result<T, StoreGone>
    where
        F: FnOnce(&mut Store, &mut WorldHost) -> T + Send + 'static,
        T: Send + 'static,
    {
        self.call_core(move |core| core.world.as_mut().map(|world| job(&mut core.store, world)))
            .await?
            .ok_or(StoreGone)
    }

    /// Queues `job` on the worlds without waiting for it; `false` when the thread is gone.
    pub(crate) fn post_world<F>(&self, job: F) -> bool
    where
        F: FnOnce(&mut Store, &mut WorldHost) + Send + 'static,
    {
        let job: Job = Box::new(move |core| {
            if let Some(world) = core.world.as_mut() {
                job(&mut core.store, world);
            }
        });
        self.tx.send(Msg::Job(job)).is_ok()
    }

    /// Queues a movement tick; `false` when the thread is gone.
    pub(crate) fn post_tick(&self, tick: Tick) -> bool {
        self.tx.send(Msg::Tick(tick)).is_ok()
    }

    /// Installs the world host built by `start` (run on the store thread with the store).
    pub(crate) async fn start_worlds<T, E, F>(&self, start: F) -> Result<Result<T, E>, StoreGone>
    where
        F: FnOnce(&mut Store) -> Result<(WorldHost, T), E> + Send + 'static,
        T: Send + 'static,
        E: Send + 'static,
    {
        self.call_core(move |core| {
            start(&mut core.store).map(|(host, value)| {
                core.world = Some(host);
                value
            })
        })
        .await
    }
}

/// The thread that owns the store and the worlds.
pub(crate) struct StoreActor {
    tx: mpsc::Sender<Msg>,
    thread: Option<thread::JoinHandle<()>>,
}

impl StoreActor {
    /// Moves `store` onto a new thread.
    pub(crate) fn spawn(store: Store) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel::<Msg>();
        let thread = thread::Builder::new()
            .name("troved-store".to_owned())
            .spawn(move || {
                run(Core { store, world: None }, &rx);
            })?;
        Ok(Self {
            tx,
            thread: Some(thread),
        })
    }

    /// A handle for sending work.
    pub(crate) fn handle(&self) -> StoreHandle {
        StoreHandle {
            tx: self.tx.clone(),
        }
    }

    /// Finishes everything queued, writes every unsaved world change, closes the database and
    /// joins the thread. Work sent after this point fails with [`StoreGone`].
    pub(crate) async fn shutdown(mut self) {
        let _ = self.tx.send(Msg::Stop);
        if let Some(thread) = self.thread.take() {
            match tokio::task::spawn_blocking(move || thread.join()).await {
                Ok(Ok(())) => debug!("store closed"),
                Ok(Err(_)) => error!("the store thread panicked"),
                Err(error) => error!(%error, "could not wait for the store thread"),
            }
        }
    }
}

impl Drop for StoreActor {
    fn drop(&mut self) {
        // Without shutdown(): let the thread finish its queue and close the database on its own.
        let _ = self.tx.send(Msg::Stop);
    }
}

fn run(mut core: Core, rx: &mpsc::Receiver<Msg>) {
    let mut next_flush = Instant::now() + FLUSH_TICK;
    let mut next_think = Instant::now() + THINK_PERIOD;
    loop {
        let wait = next_flush
            .min(next_think)
            .saturating_duration_since(Instant::now());
        match rx.recv_timeout(wait) {
            Ok(Msg::Job(job)) => {
                if catch_unwind(AssertUnwindSafe(|| job(&mut core))).is_err() {
                    error!("a store job panicked; its caller gets an error, the store stays open");
                }
            }
            Ok(Msg::Tick(tick)) => {
                if let Some(world) = core.world.as_mut()
                    && catch_unwind(AssertUnwindSafe(|| world.tick(tick))).is_err()
                {
                    error!("a movement tick panicked; it is dropped");
                }
            }
            Ok(Msg::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        let now = Instant::now();
        if now >= next_flush {
            if let Some(world) = core.world.as_mut() {
                let store = &mut core.store;
                if catch_unwind(AssertUnwindSafe(|| world.flush_due(store, now))).is_err() {
                    error!("writing world edits panicked; they stay pending");
                }
            }
            next_flush = now + FLUSH_TICK;
        }
        if now >= next_think {
            if let Some(world) = core.world.as_mut()
                && catch_unwind(AssertUnwindSafe(|| world.think(&mut core.store, now))).is_err()
            {
                error!("the mobs' thinking panicked; they think again next time");
            }
            next_think = now + THINK_PERIOD;
        }
    }
    if let Some(world) = core.world.as_mut() {
        let _ = world.flush_all(&mut core.store);
    }
    drop(core);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn jobs_run_in_order_and_shutdown_finishes_the_queue() {
        let actor = StoreActor::spawn(Store::open_in_memory().unwrap()).unwrap();
        let handle = actor.handle();
        let version = handle.call(|store| store.schema_version().unwrap()).await;
        assert!(version.unwrap() >= 1);

        let queued = handle.clone();
        let pending = tokio::spawn(async move {
            queued
                .call(|store| store.accounts().list().unwrap().len())
                .await
        });
        let panicked = handle.call(|_| panic!("boom")).await;
        assert_eq!(panicked, Err(StoreGone));
        assert_eq!(pending.await.unwrap(), Ok(0));

        // Before the worlds are set up, world jobs fail and posts do nothing.
        assert_eq!(handle.call_world(|_, _| ()).await, Err(StoreGone));
        assert!(handle.post_world(|_, _| ()));

        actor.shutdown().await;
        assert_eq!(handle.call(|_| ()).await, Err(StoreGone));
        assert!(!handle.post_world(|_, _| ()));
    }
}
