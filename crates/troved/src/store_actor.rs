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
//!
//! The thread times every item, by kind and each job by its label, and copies its numbers at
//! most every [`COPY_PERIOD`], with each world's ([`WorldHost::metrics`]), for `server.metrics`
//! ([`StoreHandle::metrics`]), which reads them without queueing anything.

use std::any::type_name;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use tokio::sync::oneshot;
use tracing::{debug, error};
use trove_admin::results::{Metrics, StoreMetrics};
use trove_store::Store;
use trove_world::mobs::TICK as THINK_PERIOD;

use crate::net::lock;
use crate::world::host::{Tick, WorldHost};

/// How often the store thread writes the world edits that are due, at the latest.
pub(crate) const FLUSH_TICK: Duration = Duration::from_secs(1);

/// How often the store thread copies its numbers for `server.metrics`, at most.
const COPY_PERIOD: Duration = Duration::from_secs(1);

/// What the store thread owns.
pub(crate) struct Core {
    pub(crate) store: Store,
    pub(crate) world: Option<WorldHost>,
}

type Job = Box<dyn FnOnce(&mut Core) + Send>;

enum Msg {
    /// A job and its label: the type name of its sender's closure, which names the function it
    /// was written in.
    Job(&'static str, Job),
    Tick(Tick),
    Stop,
}

/// What the store thread shows other threads: the items waiting, counted up by their senders
/// and down by the thread, and its numbers as it last copied them, with the instant of the copy.
struct Watch {
    waiting: AtomicU64,
    copy: Mutex<(Instant, Metrics)>,
}

/// The store is closed (troved is shutting down), its thread died, or the worlds are not set up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the store is not available (troved is shutting down)")]
pub(crate) struct StoreGone;

/// Sends work to the store thread. Cheap to clone.
#[derive(Clone)]
pub(crate) struct StoreHandle {
    tx: mpsc::Sender<Msg>,
    watch: Arc<Watch>,
}

impl fmt::Debug for StoreHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StoreHandle")
    }
}

impl StoreHandle {
    /// Runs `job`, labelled `label`, with the whole of the thread's state and returns its result.
    async fn call_core<T, F>(&self, label: &'static str, job: F) -> Result<T, StoreGone>
    where
        F: FnOnce(&mut Core) -> T + Send + 'static,
        T: Send + 'static,
    {
        let (reply_tx, reply_rx) = oneshot::channel();
        let job: Job = Box::new(move |core| {
            let _ = reply_tx.send(job(core));
        });
        if !self.send(Msg::Job(label, job)) {
            return Err(StoreGone);
        }
        reply_rx.await.map_err(|_| StoreGone)
    }

    /// Queues `msg`, counted as waiting until the thread takes it; `false` when the thread is
    /// gone.
    fn send(&self, msg: Msg) -> bool {
        self.watch.waiting.fetch_add(1, Ordering::Relaxed);
        let sent = self.tx.send(msg).is_ok();
        if !sent {
            self.watch.waiting.fetch_sub(1, Ordering::Relaxed);
        }
        sent
    }

    /// The store thread's numbers as it last copied them, with the items waiting now
    /// (`server.metrics`). Queues nothing.
    pub(crate) fn metrics(&self) -> Metrics {
        let (at, mut metrics) = lock(&self.watch.copy).clone();
        let store = &mut metrics.store;
        store.age_ms = u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX);
        store.queue_depth = self.watch.waiting.load(Ordering::Relaxed);
        metrics
    }

    /// Runs `job` on the store and returns its result.
    pub(crate) async fn call<T, F>(&self, job: F) -> Result<T, StoreGone>
    where
        F: FnOnce(&mut Store) -> T + Send + 'static,
        T: Send + 'static,
    {
        self.call_core(type_name::<F>(), move |core| job(&mut core.store))
            .await
    }

    /// Runs `job` on the worlds (with the store they write) and returns its result.
    /// [`StoreGone`] as well before [`StoreHandle::start_worlds`].
    pub(crate) async fn call_world<T, F>(&self, job: F) -> Result<T, StoreGone>
    where
        F: FnOnce(&mut Store, &mut WorldHost) -> T + Send + 'static,
        T: Send + 'static,
    {
        self.call_core(type_name::<F>(), move |core| {
            core.world.as_mut().map(|world| job(&mut core.store, world))
        })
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
        self.send(Msg::Job(type_name::<F>(), job))
    }

    /// Queues a movement tick; `false` when the thread is gone.
    pub(crate) fn post_tick(&self, tick: Tick) -> bool {
        self.send(Msg::Tick(tick))
    }

    /// Installs the world host built by `start` (run on the store thread with the store).
    pub(crate) async fn start_worlds<T, E, F>(&self, start: F) -> Result<Result<T, E>, StoreGone>
    where
        F: FnOnce(&mut Store) -> Result<(WorldHost, T), E> + Send + 'static,
        T: Send + 'static,
        E: Send + 'static,
    {
        self.call_core(type_name::<F>(), move |core| {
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
    watch: Arc<Watch>,
    thread: Option<thread::JoinHandle<()>>,
}

impl StoreActor {
    /// Moves `store` onto a new thread.
    pub(crate) fn spawn(store: Store) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel::<Msg>();
        let watch = Arc::new(Watch {
            waiting: AtomicU64::new(0),
            copy: Mutex::new((Instant::now(), Metrics::default())),
        });
        let watched = Arc::clone(&watch);
        let thread = thread::Builder::new()
            .name("troved-store".to_owned())
            .spawn(move || {
                run(Core { store, world: None }, &rx, &watched);
            })?;
        Ok(Self {
            tx,
            watch,
            thread: Some(thread),
        })
    }

    /// A handle for sending work.
    pub(crate) fn handle(&self) -> StoreHandle {
        StoreHandle {
            tx: self.tx.clone(),
            watch: Arc::clone(&self.watch),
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

/// What the store thread spent an item's time on.
enum Item {
    Job(&'static str),
    Tick,
    Nothing,
}

fn run(mut core: Core, rx: &mpsc::Receiver<Msg>, watch: &Watch) {
    let started = Instant::now();
    let mut metrics = StoreMetrics::default();
    let mut next_flush = started + FLUSH_TICK;
    let mut next_think = started + THINK_PERIOD;
    let mut next_copy = started + COPY_PERIOD;
    loop {
        let wait = next_flush
            .min(next_think)
            .saturating_duration_since(Instant::now());
        let received = rx.recv_timeout(wait);
        let began = Instant::now();
        if let Ok(Msg::Job(..) | Msg::Tick(_)) = received {
            let waiting = watch.waiting.fetch_sub(1, Ordering::Relaxed);
            metrics.queue_max = metrics.queue_max.max(waiting);
        }
        let item = match received {
            Ok(Msg::Job(label, job)) => {
                if catch_unwind(AssertUnwindSafe(|| job(&mut core))).is_err() {
                    error!("a store job panicked; its caller gets an error, the store stays open");
                }
                Item::Job(label)
            }
            Ok(Msg::Tick(tick)) => {
                let waited = began.saturating_duration_since(tick.arrived());
                metrics.tick_wait.record_duration(waited);
                if let Some(world) = core.world.as_mut()
                    && catch_unwind(AssertUnwindSafe(|| world.tick(tick))).is_err()
                {
                    error!("a movement tick panicked; it is dropped");
                }
                Item::Tick
            }
            Ok(Msg::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => Item::Nothing,
        };
        let now = Instant::now();
        let took = now.saturating_duration_since(began);
        match item {
            Item::Job(label) => {
                metrics.job.record_duration(took);
                match metrics.jobs.get_mut(label) {
                    Some(times) => times.record_duration(took),
                    None => {
                        let times = metrics.jobs.entry(label.to_owned()).or_default();
                        times.record_duration(took);
                    }
                }
            }
            Item::Tick => metrics.tick.record_duration(took),
            Item::Nothing => {}
        }
        if now >= next_copy {
            let mut worlds = Vec::new();
            if let Some(world) = core.world.as_mut() {
                metrics.think_phases = world.think_phases().clone();
                worlds = world.metrics();
            }
            metrics.at_ns = u64::try_from((now - started).as_nanos()).unwrap_or(u64::MAX);
            let copy = Metrics {
                store: metrics.clone(),
                worlds,
                ..Metrics::default()
            };
            *lock(&watch.copy) = (now, copy);
            metrics.queue_max = 0;
            next_copy = now + COPY_PERIOD;
        }
        if now >= next_flush {
            if let Some(world) = core.world.as_mut() {
                let store = &mut core.store;
                let flushing = Instant::now();
                if catch_unwind(AssertUnwindSafe(|| world.flush_due(store, now))).is_err() {
                    error!("writing world edits panicked; they stay pending");
                }
                metrics.flush.record_duration(flushing.elapsed());
            }
            next_flush = now + FLUSH_TICK;
        }
        if now >= next_think {
            if let Some(world) = core.world.as_mut() {
                let thinking = Instant::now();
                let late = thinking.saturating_duration_since(next_think);
                metrics.think_late.record_duration(late);
                metrics.think_overruns += u64::from(late > THINK_PERIOD);
                if catch_unwind(AssertUnwindSafe(|| world.think(&mut core.store, now))).is_err() {
                    error!("the mobs' thinking panicked; they think again next time");
                }
                metrics.think.record_duration(thinking.elapsed());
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
