//! The process-wide part of the telemetry: a tracing layer that counts every `warn!` and
//! `error!` by its callsite, and a panic hook that counts panics by their location, both into one
//! [`ProcessTable`]. Only the binary installs them (`main.rs`), when telemetry is on.
//!
//! The layer reads an event's metadata alone (level, module path, file and line), never a field
//! or a span, so the peer addresses in the connection spans cannot reach it. Paths are shortened
//! when a site is first counted (`shorten`): no path the table holds names a home directory.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::{Context, Layer};

use crate::net::lock;

/// One counted site: its issue class (`handler_error/warn`, `handler_error/error` or `panic`)
/// and its key (`target file:line`, or `file:line` for a panic).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Site {
    pub(crate) class: &'static str,
    pub(crate) key: String,
}

/// Counts by site since the process started; each server's telemetry takes its own deltas.
#[derive(Debug, Default)]
pub struct ProcessTable {
    sites: Mutex<HashMap<Site, u64>>,
}

impl ProcessTable {
    fn count(&self, class: &'static str, key: String) {
        *lock(&self.sites).entry(Site { class, key }).or_default() += 1;
    }

    /// Every site with its count so far.
    pub(crate) fn snapshot(&self) -> Vec<(Site, u64)> {
        let mut sites: Vec<(Site, u64)> = lock(&self.sites)
            .iter()
            .map(|(site, n)| (site.clone(), *n))
            .collect();
        sites.sort();
        sites
    }
}

/// The table the binary's layer and panic hook count into.
pub(crate) fn process() -> &'static Arc<ProcessTable> {
    static PROCESS: LazyLock<Arc<ProcessTable>> = LazyLock::new(Arc::default);
    &PROCESS
}

/// Counts every event it is given by its callsite; give it `WARN` and above (`crate::logging`).
#[derive(Debug, Clone)]
pub struct CallsiteLayer {
    table: Arc<ProcessTable>,
}

impl CallsiteLayer {
    /// A layer counting into the process's table.
    #[must_use]
    pub fn new() -> Self {
        Self::with_table(Arc::clone(process()))
    }

    /// A layer counting into `table`.
    #[must_use]
    pub fn with_table(table: Arc<ProcessTable>) -> Self {
        Self { table }
    }

    /// Every site its table counted so far, as `class key count` lines: what the table holds,
    /// for a test to read.
    #[must_use]
    pub fn counted(&self) -> Vec<String> {
        let sites = self.table.snapshot().into_iter();
        let sites = sites.map(|(site, n)| format!("{} {} {n}", site.class, site.key));
        sites.collect()
    }
}

impl Default for CallsiteLayer {
    fn default() -> Self {
        Self::new()
    }
}

impl<S: Subscriber> Layer<S> for CallsiteLayer {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let meta = event.metadata();
        let class = match *meta.level() {
            Level::ERROR => "handler_error/error",
            Level::WARN => "handler_error/warn",
            _ => return,
        };
        let file = meta.file().map_or_else(|| "-".to_owned(), shorten);
        let line = meta.line().unwrap_or(0);
        self.table
            .count(class, format!("{} {file}:{line}", meta.target()));
    }
}

/// Counts each panic by its location into the process's table, then runs the hook it replaces.
/// The panic's message is never kept.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(at) = info.location() {
            let key = format!("{}:{}", shorten(at.file()), at.line());
            process().count("panic", key);
        }
        previous(info);
    }));
}

/// A source path as the telemetry keeps it: a workspace-relative path as it is, a crates.io
/// dependency's from its crate folder (`tokio-1.48.0/src/...`), the standard library's as
/// `std/...`, and any other absolute path as `<abs>/<file name>`.
pub(crate) fn shorten(path: &str) -> String {
    let path = path.replace('\\', "/");
    if let Some(at) = path.find("/registry/src/") {
        let rest = &path[at + "/registry/src/".len()..];
        // Past the index folder (`index.crates.io-<hash>`).
        if let Some((_, crate_path)) = rest.split_once('/') {
            return crate_path.to_owned();
        }
    }
    if path.starts_with("/rustc/")
        && let Some(at) = path.find("/library/")
    {
        return format!("std/{}", &path[at + "/library/".len()..]);
    }
    if path.starts_with('/') || path.contains(":/") {
        let name = path.rsplit('/').next().unwrap_or_default();
        return format!("<abs>/{name}");
    }
    path
}

#[cfg(test)]
mod tests {
    use tracing_subscriber::layer::SubscriberExt;

    use super::*;

    #[test]
    fn the_callsite_layer_keeps_the_callsite_and_no_field_or_span() {
        let table = Arc::new(ProcessTable::default());
        let subscriber =
            tracing_subscriber::registry().with(CallsiteLayer::with_table(Arc::clone(&table)));
        let line = tracing::subscriber::with_default(subscriber, || {
            let span = tracing::info_span!("world", peer = "127.0.0.1");
            let _entered = span.enter();
            tracing::info!(note = "MARKER-INFO", "not counted");
            let line = line!() + 1;
            tracing::warn!(secret = "MARKER-FIELD", "a warning about MARKER-TEXT");
            line
        });
        let sites = table.snapshot();
        assert_eq!(
            sites,
            vec![(
                Site {
                    class: "handler_error/warn",
                    key: format!(
                        "libretrvd::telemetry::layer::tests crates/libretrvd/src/telemetry/layer.rs:{line}"
                    ),
                },
                1
            )]
        );
        let text = format!("{sites:?}");
        for leak in ["127.0.0.1", "MARKER", "/home/"] {
            assert!(!text.contains(leak), "{leak} in {text}");
        }
        // A dependency's and the standard library's absolute paths keep no home directory.
        let registry = "/home/someone/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/tokio-1.48.0/src/runtime/task.rs";
        assert_eq!(shorten(registry), "tokio-1.48.0/src/runtime/task.rs");
        assert_eq!(
            shorten("/rustc/90b35a6239c3d8bdabc530a6a0816f7ff89a0aaf/library/core/src/option.rs"),
            "std/core/src/option.rs"
        );
        assert_eq!(shorten("/home/someone/src/thing.rs"), "<abs>/thing.rs");
        assert_eq!(
            shorten("crates/libretrvd/src/net.rs"),
            "crates/libretrvd/src/net.rs"
        );
    }
}
