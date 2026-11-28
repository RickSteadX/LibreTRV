//! Threads that make generated ground ahead of the world threads.
//!
//! A column of generated ground takes about a millisecond to make and encode in a release build
//! (docs/worldgen.md section 8). Made inside the movement update that streamed it, a batch of new
//! columns held up every other player of the world. With a pool on its terrain
//! ([`crate::ColumnTerrain::attach_pool`]) the stream sends only the columns already made and has
//! the pool make the others ([`crate::ColumnTerrain::warm`]); without one, as in tests, a column is
//! made when it is sent.
//!
//! The pool is shared by every world. Its jobs run by need ([`Need`]): those needed now first (a
//! world's entry), in the order they came; then the worlds' in turn, one job of each world at a
//! time, each world's nearest first. A job that is no longer wanted when its turn comes drops
//! itself ([`crate::ColumnTerrain::warm`]). The threads run below the world threads' priority
//! ([`GROUND_NICE`]), so a busy pool takes no time a world's think needs. A job that panics is
//! dropped and the thread goes on. The threads end once the pool is dropped and the queue is
//! empty.

use std::collections::{BTreeMap, VecDeque};
use std::ops::Bound;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use tracing::{error, warn};

type Job = Box<dyn FnOnce() + Send>;

/// How much nicer than trvd's other threads the ground threads run (ours): a world thread that
/// wants a core gets it about three times as often as a ground thread.
pub const GROUND_NICE: i32 = 5;

/// When a job is needed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// Now: someone waits for it.
    Now,
    /// Ahead of the stream of the world `world` (any number that tells the worlds apart), `rank`
    /// its place among that world's jobs, the lowest first.
    Ahead {
        /// The world.
        world: usize,
        /// Its place.
        rank: u64,
    },
}

/// The ground threads. Cheap to share as `Arc<GroundPool>`.
pub struct GroundPool {
    shared: Arc<Shared>,
    threads: usize,
}

struct Shared {
    queue: Mutex<Queue>,
    more: Condvar,
}

/// The jobs waiting for a thread.
#[derive(Default)]
struct Queue {
    now: VecDeque<Job>,
    /// Per world, its jobs by rank, then by arrival.
    ahead: BTreeMap<usize, BTreeMap<(u64, u64), Job>>,
    /// The world whose job ran last.
    turn: Option<usize>,
    arrivals: u64,
    len: usize,
    closed: bool,
}

impl Queue {
    fn push(&mut self, need: Need, job: Job) {
        match need {
            Need::Now => self.now.push_back(job),
            Need::Ahead { world, rank } => {
                self.arrivals += 1;
                let jobs = self.ahead.entry(world).or_default();
                jobs.insert((rank, self.arrivals), job);
            }
        }
        self.len += 1;
    }

    /// The next job needed now.
    fn pop_now(&mut self) -> Option<Job> {
        let job = self.now.pop_front()?;
        self.len -= 1;
        Some(job)
    }

    /// The next job: one needed now, else the first of the next world after the last served.
    fn pop(&mut self) -> Option<Job> {
        let job = self.now.pop_front().or_else(|| {
            let after = self.turn.map_or(Bound::Unbounded, Bound::Excluded);
            let next = (self.ahead.range((after, Bound::Unbounded)).next())
                .or_else(|| self.ahead.iter().next())
                .map(|(&world, _)| world)?;
            let jobs = self.ahead.get_mut(&next)?;
            let (_, job) = jobs.pop_first()?;
            if jobs.is_empty() {
                self.ahead.remove(&next);
            }
            self.turn = Some(next);
            Some(job)
        })?;
        self.len -= 1;
        Some(job)
    }
}

impl std::fmt::Debug for GroundPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GroundPool")
            .field("threads", &self.threads)
            .field("queued", &self.queued())
            .finish()
    }
}

impl GroundPool {
    /// A pool of `threads` threads (at least one), named `trvd-ground-<n>`.
    ///
    /// # Errors
    ///
    /// When a thread cannot be started.
    pub fn new(threads: usize) -> std::io::Result<Arc<Self>> {
        let threads = threads.max(1);
        let shared = Arc::new(Shared {
            queue: Mutex::default(),
            more: Condvar::new(),
        });
        for n in 0..threads {
            let shared = Arc::clone(&shared);
            thread::Builder::new()
                .name(format!("trvd-ground-{n}"))
                .spawn(move || {
                    lower_priority();
                    while let Some(job) = shared.next() {
                        if catch_unwind(AssertUnwindSafe(job)).is_err() {
                            error!(
                                "making a column of ground panicked; the stream makes it when it \
                                 sends it"
                            );
                        }
                    }
                })?;
        }
        Ok(Arc::new(Self { shared, threads }))
    }

    /// Queues `job`, needed now.
    pub fn spawn(&self, job: impl FnOnce() + Send + 'static) {
        self.queue(Need::Now, job);
    }

    /// Queues `job`, needed as `need` says.
    pub fn queue(&self, need: Need, job: impl FnOnce() + Send + 'static) {
        self.shared.lock().push(need, Box::new(job));
        self.shared.more.notify_one();
    }

    /// Runs the jobs needed now on the calling thread too, until none waits.
    pub fn help(&self) {
        loop {
            let job = self.shared.lock().pop_now();
            let Some(job) = job else {
                return;
            };
            if catch_unwind(AssertUnwindSafe(job)).is_err() {
                error!("making a column of ground panicked; the stream makes it when it sends it");
            }
        }
    }

    /// The jobs waiting for a thread.
    pub fn queued(&self) -> usize {
        self.shared.lock().len
    }

    /// How many threads it has.
    pub fn threads(&self) -> usize {
        self.threads
    }
}

impl Drop for GroundPool {
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.more.notify_all();
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The next job, waiting for one; `None` once the pool is gone and the queue empty.
    fn next(&self) -> Option<Job> {
        let mut queue = self.lock();
        loop {
            if let Some(job) = queue.pop() {
                return Some(job);
            }
            if queue.closed {
                return None;
            }
            queue = self
                .more
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// Puts the calling thread [`GROUND_NICE`] below its priority, as far as the system allows.
fn lower_priority() {
    #[cfg(target_os = "linux")]
    {
        use rustix::process::{getpriority_process, setpriority_process};
        // On Linux a thread's id names it alone to the priority calls.
        let me = Some(rustix::thread::gettid());
        let lowered = getpriority_process(me)
            .and_then(|nice| setpriority_process(me, (nice + GROUND_NICE).min(19)));
        if let Err(why) = lowered {
            warn!(%why, "a ground thread keeps the priority of the world threads");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jobs_run_by_need_then_by_world_in_turn_and_rank() {
        let mut queue = Queue::default();
        let order = Arc::new(Mutex::new(Vec::new()));
        let job = |name: &'static str| -> Job {
            let order = Arc::clone(&order);
            Box::new(move || order.lock().unwrap().push(name))
        };
        let ahead = |world, rank| Need::Ahead { world, rank };
        queue.push(ahead(1, 5), job("a far"));
        queue.push(ahead(1, 0), job("a near"));
        queue.push(ahead(2, 3), job("b"));
        queue.push(Need::Now, job("entry"));
        queue.push(ahead(1, 1), job("a next"));
        assert_eq!(queue.len, 5);
        while let Some(job) = queue.pop() {
            job();
        }
        let order = order.lock().unwrap().clone();
        assert_eq!(order, ["entry", "a near", "b", "a next", "a far"]);
        assert_eq!(queue.len, 0);
    }
}
