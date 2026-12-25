//! Work shared out over the machine's CPU threads.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

/// The threads [`share_out`] uses at most. Each leaves some memory with the allocator when it
/// ends, and past this many the time gained is small.
const MOST: usize = 8;

/// What `work` gives for each of `items`, in their order. The calling thread and others share them
/// out, as many as the machine has CPU threads and at most 8.
pub fn share_out<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    share_out_over(cpu_threads().min(MOST), || {}, items, work)
}

/// The CPU threads of the machine.
#[must_use]
pub fn cpu_threads() -> usize {
    thread::available_parallelism().map_or(1, usize::from)
}

/// [`share_out`] over `threads` threads, each but the calling one running `begin` first.
pub fn share_out_over<T: Sync, R: Send>(
    threads: usize,
    begin: impl Fn() + Sync,
    items: &[T],
    work: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let take = || {
        let mut done = Vec::new();
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(at) else {
                return done;
            };
            done.push((at, work(item)));
        }
    };
    let mut done = thread::scope(|scope| {
        // A thread the system refuses leaves its share to the others.
        let others: Vec<_> = (1..threads.min(items.len()))
            .filter_map(|n| {
                let named = thread::Builder::new().name(format!("trvd-share-{n}"));
                let shared = named.spawn_scoped(scope, || {
                    begin();
                    take()
                });
                shared.ok()
            })
            .collect();
        let mut done = take();
        for other in others {
            match other.join() {
                Ok(part) => done.extend(part),
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
        done
    });
    done.sort_unstable_by_key(|&(at, _)| at);
    done.into_iter().map(|(_, result)| result).collect()
}

#[cfg(test)]
mod tests {
    use super::share_out;

    #[test]
    fn results_keep_items_order() {
        let items: Vec<u32> = (0..1_000).collect();
        let doubled = share_out(&items, |&n| n * 2);
        assert!(doubled.iter().zip(&items).all(|(&d, &n)| d == n * 2));
        assert_eq!(doubled.len(), items.len());
        assert!(share_out(&[] as &[u32], |&n| n).is_empty());
    }
}
