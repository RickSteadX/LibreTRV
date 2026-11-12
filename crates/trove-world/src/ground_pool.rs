//! Threads that make generated ground ahead of the world threads.
//!
//! A column of generated ground takes 2 to 3 ms to make and encode in a release build (troved's
//! load benchmark, 2026-11-12). Made inside the movement update that streamed it, a batch of new
//! columns held up every other player of the world for tens of milliseconds. With a pool on its
//! terrain ([`crate::ColumnTerrain::attach_pool`]) the stream sends only the columns already made
//! and has the pool make the others ([`crate::ColumnTerrain::warm`]); without one, as in tests,
//! a column is made when it is sent.
//!
//! The pool is shared by every world. Its jobs run in the order they came; a job that panics is
//! dropped and the thread goes on. The threads end once the pool is dropped and the queue is
//! empty.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread;

use tracing::error;

type Job = Box<dyn FnOnce() + Send>;

/// The ground threads. Cheap to share as `Arc<GroundPool>`.
pub struct GroundPool {
    tx: mpsc::Sender<Job>,
    queued: Arc<AtomicUsize>,
    threads: usize,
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
    /// A pool of `threads` threads (at least one), named `troved-ground-<n>`.
    ///
    /// # Errors
    ///
    /// When a thread cannot be started.
    pub fn new(threads: usize) -> std::io::Result<Arc<Self>> {
        let threads = threads.max(1);
        let (tx, rx) = mpsc::channel::<Job>();
        let rx = Arc::new(Mutex::new(rx));
        let queued = Arc::new(AtomicUsize::new(0));
        for n in 0..threads {
            let rx = Arc::clone(&rx);
            let queued = Arc::clone(&queued);
            thread::Builder::new()
                .name(format!("troved-ground-{n}"))
                .spawn(move || {
                    loop {
                        let job = rx.lock().unwrap_or_else(PoisonError::into_inner).recv();
                        let Ok(job) = job else {
                            break;
                        };
                        queued.fetch_sub(1, Ordering::Relaxed);
                        if catch_unwind(AssertUnwindSafe(job)).is_err() {
                            error!(
                                "making a column of ground panicked; the stream makes it when it \
                                 sends it"
                            );
                        }
                    }
                })?;
        }
        Ok(Arc::new(Self {
            tx,
            queued,
            threads,
        }))
    }

    /// Queues `job`.
    pub fn spawn(&self, job: impl FnOnce() + Send + 'static) {
        self.queued.fetch_add(1, Ordering::Relaxed);
        if self.tx.send(Box::new(job)).is_err() {
            self.queued.fetch_sub(1, Ordering::Relaxed);
        }
    }

    /// The jobs waiting for a thread.
    pub fn queued(&self) -> usize {
        self.queued.load(Ordering::Relaxed)
    }

    /// How many threads it has.
    pub fn threads(&self) -> usize {
        self.threads
    }
}
