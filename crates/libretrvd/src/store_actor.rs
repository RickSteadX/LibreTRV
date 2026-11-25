//! The store and the worlds on their own thread, so database work and world logic never block
//! the async runtime.
//!
//! [`StoreActor`] owns the one [`Store`] (libretrv-store's ownership rule: a single connection,
//! never used concurrently) and, once [`StoreHandle::start_worlds`] ran, the [`WorldHost`] with
//! libretrv-world's registry, on a dedicated OS thread. It runs what it is sent one at a time, in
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
//! (`Registry::flush_due`), and every [`libretrv_world::mobs::TICK`] it runs libretrv-world's tick
//! (`WorldHost::think`, which calls `Registry::tick`: the mobs think, players heal, worn blocks
//! regrow). [`StoreActor::shutdown`] runs everything already queued, writes every unsaved world
//! change (`Registry::flush_all`), then closes the database (SQLite checkpoints the WAL on close).

use std::any::type_name;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use libretrv_admin::results::{Metrics, StoreMetrics};
use libretrv_store::Store;
use libretrv_world::mobs::TICK as THINK_PERIOD;
use tokio::sync::oneshot;
use tracing::{debug, error};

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

/// The store is closed (trvd is shutting down), its thread died, or the worlds are not set up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the store is not available (trvd is shutting down)")]
pub(crate) struct StoreGone;

/// Sends work to the store thread: store jobs, and jobs on the host it keeps for what concerns
/// no served world ([`StoreHandle::call_host`]). Cheap to clone.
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

/// Sends work to the thread of a world: its own (`trvd-world-<n>`), or the store thread when the
/// store is in memory and every world runs there. Cheap to clone.
#[derive(Clone, Debug)]
pub(crate) struct WorldHandle(StoreHandle);

impl WorldHandle {
    /// Runs `job` on the world's host (with its thread's store connection) and returns its
    /// result. [`StoreGone`] as well before the host is installed. The job is queued at once,
    /// so the future holds no borrow of the handle.
    pub(crate) fn call_world<T, F>(
        &self,
        job: F,
    ) -> impl Future<Output = Result<T, StoreGone>> + Send + use<T, F>
    where
        F: FnOnce(&mut Store, &mut WorldHost) -> T + Send + 'static,
        T: Send + 'static,
    {
        self.0.call_host(job)
    }

    /// Queues `job` on the world's host without waiting for it; `false` when the thread is gone.
    pub(crate) fn post_world<F>(&self, job: F) -> bool
    where
        F: FnOnce(&mut Store, &mut WorldHost) + Send + 'static,
    {
        let job: Job = Box::new(move |core| {
            if let Some(world) = core.world.as_mut() {
                job(&mut core.store, world);
            }
        });
        self.0.send(Msg::Job(type_name::<F>(), job))
    }

    /// Queues a movement tick; `false` when the thread is gone.
    pub(crate) fn post_tick(&self, tick: Tick) -> bool {
        self.0.send(Msg::Tick(tick))
    }

    /// The thread's numbers as it last copied them ([`StoreHandle::metrics`]).
    pub(crate) fn metrics(&self) -> Metrics {
        self.0.metrics()
    }

    /// Whether `other` sends to the same thread.
    pub(crate) fn same_thread(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0.watch, &other.0.watch)
    }
}

impl From<StoreHandle> for WorldHandle {
    fn from(handle: StoreHandle) -> Self {
        Self(handle)
    }
}

impl StoreHandle {
    /// Queues `job`, labelled `label`, with the whole of the thread's state; the future gives its
    /// result.
    fn call_core<T, F>(
        &self,
        label: &'static str,
        job: F,
    ) -> impl Future<Output = Result<T, StoreGone>> + Send + use<T, F>
    where
        F: FnOnce(&mut Core) -> T + Send + 'static,
        T: Send + 'static,
    {
        let (reply_tx, reply_rx) = oneshot::channel();
        let job: Job = Box::new(move |core| {
            let _ = reply_tx.send(job(core));
        });
        let sent = self.send(Msg::Job(label, job));
        async move {
            if !sent {
                return Err(StoreGone);
            }
            reply_rx.await.map_err(|_| StoreGone)
        }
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
    pub(crate) fn call<T, F>(
        &self,
        job: F,
    ) -> impl Future<Output = Result<T, StoreGone>> + Send + use<T, F>
    where
        F: FnOnce(&mut Store) -> T + Send + 'static,
        T: Send + 'static,
    {
        self.call_core(type_name::<F>(), move |core| job(&mut core.store))
    }

    /// Runs `job` on the thread's host (with the store it writes) and returns its result: on the
    /// store thread, the host of what concerns no served world; [`StoreGone`] before
    /// [`StoreHandle::start_worlds`].
    pub(crate) fn call_host<T, F>(
        &self,
        job: F,
    ) -> impl Future<Output = Result<T, StoreGone>> + Send + use<T, F>
    where
        F: FnOnce(&mut Store, &mut WorldHost) -> T + Send + 'static,
        T: Send + 'static,
    {
        let done = self.call_core(type_name::<F>(), move |core| {
            core.world.as_mut().map(|world| job(&mut core.store, world))
        });
        async move { done.await?.ok_or(StoreGone) }
    }

    /// Installs the world host built by `start` (run on the thread with its store).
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
    /// Moves `store` onto a new thread, the store thread.
    pub(crate) fn spawn(store: Store) -> std::io::Result<Self> {
        Self::spawn_named(store, "trvd-store".to_owned())
    }

    /// Moves `store`, a connection of its own, onto a new thread for a world,
    /// `trvd-world-<n>`, whose host [`StoreHandle::start_worlds`] installs
    /// (`crate::world_threads`).
    pub(crate) fn spawn_world(store: Store, n: u64) -> std::io::Result<Self> {
        Self::spawn_named(store, format!("trvd-world-{n}"))
    }

    fn spawn_named(store: Store, name: String) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel::<Msg>();
        let watch = Arc::new(Watch {
            waiting: AtomicU64::new(0),
            copy: Mutex::new((Instant::now(), Metrics::default())),
        });
        let watched = Arc::clone(&watch);
        let thread = thread::Builder::new().name(name).spawn(move || {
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
    // The last job's label, which a slow think's sample names.
    let mut last_job = "-";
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
                let had_host = core.world.is_some();
                if catch_unwind(AssertUnwindSafe(|| job(&mut core))).is_err() {
                    error!("a store job panicked; its caller gets an error, the store stays open");
                    if let Some(world) = core.world.as_mut() {
                        world.tally_panic(format!("job:{label}"));
                    }
                }
                last_job = label;
                // A host just installed: its world's numbers are read at once.
                if !had_host && core.world.is_some() {
                    next_copy = began;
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
                    world.tally_panic("tick");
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
                world.merge_telemetry();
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
                    world.tally_panic("flush");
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
                    world.tally_panic("think");
                }
                let took = thinking.elapsed();
                metrics.think.record_duration(took);
                world.after_think(took, last_job);
            }
            next_think = now + THINK_PERIOD;
        }
    }
    if let Some(world) = core.world.as_mut() {
        let _ = world.flush_all(&mut core.store);
        world.merge_telemetry();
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
        let world = WorldHandle::from(handle.clone());
        assert_eq!(handle.call_host(|_, _| ()).await, Err(StoreGone));
        assert_eq!(world.call_world(|_, _| ()).await, Err(StoreGone));
        assert!(world.post_world(|_, _| ()));

        actor.shutdown().await;
        assert_eq!(handle.call(|_| ()).await, Err(StoreGone));
        assert!(!world.post_world(|_, _| ()));
    }
}
