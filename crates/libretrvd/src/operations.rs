//! Operations: the numbers of `trvctl server metrics` and of the scrape endpoint
//! (`listen.metrics`, `GET /metrics` in Prometheus text), and the item ledger's pruning
//! (`store.item_log_days`, `libretrv_store::Ledger`).

use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use libretrv_admin::http::{self, Method, Response};
use libretrv_admin::results::{Metrics, StoreMetrics};
use libretrv_store::Store;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use tracing::{debug, info, warn};

use crate::server::Shared;

/// How often the item ledger drops its rows older than `store.item_log_days`.
const PRUNE_EVERY: Duration = Duration::from_secs(3600);
/// The rows one write of a prune drops, and the pause before its next. The worlds' own writes wait
/// for each, and each puts about a page a row into the WAL, as rows of one time lie all over the
/// index by account. At this pace that is some 60 MiB between two checkpoints
/// (`crate::world_threads`), however long the list.
const PRUNE_ROWS: u32 = 500;
const PRUNE_PAUSE: Duration = Duration::from_secs(1);

/// Scrapes answered at once.
const SCRAPES: usize = 8;

/// The numbers of `server.metrics`: the store thread's, each world thread's and each world's.
pub(crate) fn metrics(shared: &Shared) -> Metrics {
    let mut metrics = shared.store.metrics();
    // Each world thread's numbers and its world's (`crate::world_threads`).
    if shared.threads.threaded() {
        for host in shared.worlds.hosts() {
            let thread = host.metrics();
            let worlds = thread.worlds.iter().map(|world| world.name.clone());
            metrics
                .threads
                .push(libretrv_admin::results::ThreadMetrics {
                    worlds: worlds.collect(),
                    thread: thread.store,
                });
            metrics.worlds.extend(thread.worlds);
        }
    }
    metrics.ground_queued = shared.threads.ground_queued();
    shared.counted.fill(&mut metrics);
    metrics
}

/// Prometheus' text format, one family at a time.
#[derive(Default)]
struct Text(String);

impl Text {
    fn family(&mut self, name: &str, kind: &str, help: &str) {
        let _ = writeln!(
            self.0,
            "# HELP trvd_{name} {help}\n# TYPE trvd_{name} {kind}"
        );
    }

    fn sample(&mut self, name: &str, labels: &[(&str, &str)], value: impl std::fmt::Display) {
        let _ = write!(self.0, "trvd_{name}");
        if !labels.is_empty() {
            let labels: Vec<String> = labels
                .iter()
                .map(|(key, value)| format!("{key}=\"{}\"", escape(value)))
                .collect();
            let _ = write!(self.0, "{{{}}}", labels.join(","));
        }
        let _ = writeln!(self.0, " {value}");
    }

    fn one(&mut self, name: &str, kind: &str, help: &str, value: impl std::fmt::Display) {
        self.family(name, kind, help);
        self.sample(name, &[], value);
    }
}

fn escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

/// A family of each thread's: its name, kind, help and value.
type Family = (
    &'static str,
    &'static str,
    &'static str,
    fn(&StoreMetrics) -> f64,
);

fn seconds(ns: u64) -> f64 {
    ns as f64 / 1e9
}

/// The scrape's text: sessions, worlds, each thread's queue and time, the bytes and the budget.
pub(crate) fn prometheus(shared: &Shared) -> String {
    let metrics = metrics(shared);
    let net = shared.traffic.report();
    let mut text = Text::default();
    text.one("up", "gauge", "1 while trvd answers.", 1);
    text.one(
        "uptime_seconds",
        "gauge",
        "Seconds since trvd started.",
        shared.started.elapsed().as_secs(),
    );
    text.one(
        "sessions",
        "gauge",
        "Sessions logged in.",
        shared.registry.summaries().len(),
    );
    text.one(
        "connections_anonymous",
        "gauge",
        "Connections not logged in yet.",
        net.anonymous,
    );
    text.one("worlds", "gauge", "Worlds loaded.", metrics.worlds.len());
    text.family("world_players", "gauge", "Players in each world.");
    for world in &metrics.worlds {
        let kind = format!("{:?}", world.kind).to_lowercase();
        let labels = [("world", world.name.as_str()), ("kind", kind.as_str())];
        text.sample("world_players", &labels, world.players);
    }
    text.family("world_mobs", "gauge", "Mobs in each world.");
    for world in &metrics.worlds {
        text.sample("world_mobs", &[("world", world.name.as_str())], world.mobs);
    }
    let mut threads: Vec<(String, &StoreMetrics)> = vec![("store".into(), &metrics.store)];
    for thread in &metrics.threads {
        let name = thread
            .worlds
            .first()
            .cloned()
            .unwrap_or_else(|| "starting".into());
        threads.push((name, &thread.thread));
    }
    let per_thread: [Family; 6] = [
        (
            "thread_queue_depth",
            "gauge",
            "Items waiting for the thread.",
            |m| m.queue_depth as f64,
        ),
        (
            "thread_age_milliseconds",
            "gauge",
            "Age of the thread's numbers; over 2000 one item holds it.",
            |m| m.age_ms as f64,
        ),
        (
            "thread_busy_seconds_total",
            "counter",
            "Time the thread spent on its items.",
            |m| seconds(m.busy_ns()),
        ),
        (
            "thread_think_overruns_total",
            "counter",
            "Thinks that started over one period late.",
            |m| m.think_overruns as f64,
        ),
        (
            "thread_ticks_dropped",
            "gauge",
            "Movement ticks not queued when read.",
            |m| m.ticks_dropped as f64,
        ),
        (
            "thread_think_seconds_max",
            "gauge",
            "The longest think.",
            |m| seconds(m.think.max),
        ),
    ];
    for (name, kind, help, value) in per_thread {
        text.family(name, kind, help);
        for (thread, numbers) in &threads {
            text.sample(name, &[("thread", thread)], value(numbers));
        }
    }
    text.one(
        "ground_queued",
        "gauge",
        "Columns of ground waiting for the ground threads.",
        metrics.ground_queued,
    );
    text.family("bytes_total", "counter", "Bytes moved since trvd started.");
    text.sample("bytes_total", &[("direction", "read")], net.total.read);
    text.sample(
        "bytes_total",
        &[("direction", "written")],
        net.total.written,
    );
    if let Some(budget) = &net.budget {
        text.one(
            "budget_bytes",
            "gauge",
            "The traffic budget of its period.",
            budget.budget.bytes,
        );
        text.one(
            "budget_used_bytes",
            "gauge",
            "Bytes of the budget's period so far.",
            budget.used.read + budget.used.written,
        );
        text.one(
            "budget_projected_bytes",
            "gauge",
            "Bytes the period ends at, at this run's average rate.",
            budget.projected,
        );
    }
    text.0
}

/// Serves the scrape endpoint on `listener` until trvd shuts down.
pub(crate) fn serve_metrics(shared: &Arc<Shared>, listener: TcpListener) {
    let scrapes = Arc::new(Semaphore::new(SCRAPES));
    let shared = Arc::clone(shared);
    shared.tracker.clone().spawn(async move {
        loop {
            let Ok(permit) = Arc::clone(&scrapes).acquire_owned().await else {
                break;
            };
            let accepted = tokio::select! {
                () = shared.shutdown.cancelled() => break,
                accepted = listener.accept() => accepted,
            };
            let mut stream = match accepted {
                Ok((stream, _)) => stream,
                Err(error) => {
                    warn!(%error, "metrics endpoint: accept failed; retrying");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            let shared = Arc::clone(&shared);
            shared.tracker.clone().spawn(async move {
                let response = match http::read_request(&mut stream).await {
                    Ok(request) if request.method == Method::Get && request.path == "/metrics" => {
                        Response::new(
                            200,
                            "text/plain; version=0.0.4; charset=utf-8",
                            prometheus(&shared),
                        )
                    }
                    Ok(_) => Response::text(404, "not found"),
                    Err(http::ParseError::Closed) => return,
                    Err(error) => Response::text(error.status(), error.to_string()),
                };
                let _ = stream.write_all(&response.to_bytes()).await;
                let _ = stream.shutdown().await;
                drop(permit);
            });
        }
        debug!("metrics endpoint closed");
    });
}

/// Prunes the item ledger every [`PRUNE_EVERY`] until trvd shuts down.
pub(crate) fn serve(shared: &Arc<Shared>) {
    let shared = Arc::clone(shared);
    shared.tracker.clone().spawn(async move {
        loop {
            tokio::select! {
                () = shared.shutdown.cancelled() => break,
                () = tokio::time::sleep(PRUNE_EVERY) => {}
            }
            let days = shared.reload.item_log_days.load(Ordering::Relaxed);
            let mut dropped = 0;
            loop {
                let prune = move |store: &mut Store| store.ledger().prune(days, PRUNE_ROWS);
                match shared.store.call(prune).await {
                    Ok(Ok(rows)) => {
                        dropped += rows;
                        if rows < u64::from(PRUNE_ROWS) {
                            break;
                        }
                    }
                    Ok(Err(error)) => {
                        warn!(%error, "the item ledger could not be pruned");
                        break;
                    }
                    Err(_) => break,
                }
                tokio::select! {
                    () = shared.shutdown.cancelled() => break,
                    () = tokio::time::sleep(PRUNE_PAUSE) => {}
                }
            }
            if dropped > 0 {
                info!(
                    rows = dropped,
                    days, "the item ledger's old rows were dropped"
                );
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sample_escapes_its_labels() {
        let mut text = Text::default();
        text.one("up", "gauge", "Up.", 1);
        text.sample("world_players", &[("world", "a\"b")], 2);
        assert_eq!(
            text.0,
            "# HELP trvd_up Up.\n# TYPE trvd_up gauge\ntrvd_up 1\ntrvd_world_players{world=\"a\\\"b\"} 2\n"
        );
    }
}
