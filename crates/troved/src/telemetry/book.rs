//! The telemetry's counts: [`Sum`], the rows of a period or a window merged by one set of rules,
//! and [`Delta`], what a connection ([`super::conn::ConnTally`]) or a world host counts on its own
//! between two merges.
//!
//! The merge rules, the same in the book, across records and in a window: counts sum, a peak
//! takes the larger, `first` the earlier and `last` the later, histograms merge bucket by
//! bucket, shapes keep a union of at most [`MAX_SHAPES`], samples the newest of their ring, and
//! each table keeps at most [`MAX_KEYS`] keys, the rest counted under `<overflow>`.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fmt;
use std::time::{Duration, Instant};

use serde_json::Value;
use time::OffsetDateTime;
use trove_admin::results::{CallRow, Histogram, IssueRow, ReplyRow, UsageRow};

use super::catalog::Catalog;

/// Keys a table keeps; the rest are counted under [`OVERFLOW`].
pub(crate) const MAX_KEYS: usize = 4_096;
/// The key past [`MAX_KEYS`].
pub(crate) const OVERFLOW: &str = "<overflow>";
/// Shapes a call keeps.
pub(crate) const MAX_SHAPES: usize = 4;
/// World kinds a call counts by.
pub(crate) const MAX_WORLDS: usize = 8;
/// Reasons a call keeps for its `ignored` outcomes.
const MAX_REASONS: usize = 8;
/// Samples a kind keeps, unless [`ring_size`] says otherwise.
const SAMPLES: usize = 16;

/// The samples a kind keeps: 8 crash suspects, 16 of anything else.
fn ring_size(kind: &str) -> usize {
    if kind == "crash_suspects" { 8 } else { SAMPLES }
}

/// A UTC minute, as minutes since the Unix epoch; written `2026-11-24T10:01Z`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Minute(pub(crate) i64);

impl Minute {
    pub(crate) fn now() -> Self {
        Self::at(OffsetDateTime::now_utc())
    }

    pub(crate) fn at(time: OffsetDateTime) -> Self {
        Self(time.unix_timestamp().div_euclid(60))
    }

    /// Reads [`Minute`]'s text form.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let format = time::macros::format_description!("[year]-[month]-[day]T[hour]:[minute]Z");
        let time = time::PrimitiveDateTime::parse(text, format).ok()?;
        Some(Self::at(time.assume_utc()))
    }

    pub(crate) fn time(self) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(self.0.saturating_mul(60))
            .unwrap_or(OffsetDateTime::UNIX_EPOCH)
    }
}

impl fmt::Display for Minute {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let time = self.time();
        write!(
            f,
            "{:04}-{:02}-{:02}T{:02}:{:02}Z",
            time.year(),
            u8::from(time.month()),
            time.day(),
            time.hour(),
            time.minute()
        )
    }
}

fn earlier(a: &mut String, b: &str) {
    if a.is_empty() || (!b.is_empty() && b < a.as_str()) {
        b.clone_into(a);
    }
}

fn later(a: &mut String, b: &str) {
    if b > a.as_str() {
        b.clone_into(a);
    }
}

/// Adds `n` to `key` of `map`, under [`OVERFLOW`] once the map holds `max` keys.
fn add_bounded(map: &mut BTreeMap<String, u64>, key: &str, n: u64, max: usize) {
    if let Some(count) = map.get_mut(key) {
        *count += n;
        return;
    }
    let key = if map.len() >= max { OVERFLOW } else { key };
    *map.entry(key.to_owned()).or_default() += n;
}

/// The entry of `key`, or of `overflow` once `map` holds [`MAX_KEYS`] keys.
fn bounded<K: Ord, V: Default>(
    map: &mut BTreeMap<K, V>,
    key: K,
    overflow: impl FnOnce() -> K,
) -> &mut V {
    let key = if map.len() >= MAX_KEYS && !map.contains_key(&key) {
        overflow()
    } else {
        key
    };
    map.entry(key).or_default()
}

type CallKey = (String, String, String, Option<i64>);

/// Rows merged by the module's rules.
#[derive(Debug, Clone, Default)]
pub(crate) struct Sum {
    calls: BTreeMap<CallKey, CallRow>,
    replies: BTreeMap<String, ReplyRow>,
    issues: BTreeMap<(String, String), IssueRow>,
    usage: BTreeMap<(String, String, Option<String>), UsageRow>,
    hist: BTreeMap<String, Histogram>,
    samples: BTreeMap<String, VecDeque<Value>>,
}

/// A [`Sum`]'s rows, sorted by their keys.
#[derive(Debug, Clone, Default)]
pub(crate) struct Rows {
    pub(crate) calls: Vec<CallRow>,
    pub(crate) replies: Vec<ReplyRow>,
    pub(crate) issues: Vec<IssueRow>,
    pub(crate) usage: Vec<UsageRow>,
    pub(crate) hist: BTreeMap<String, Histogram>,
    pub(crate) samples: BTreeMap<String, Vec<Value>>,
}

impl Sum {
    pub(crate) fn add_call(&mut self, row: &CallRow) {
        let key = (row.role.clone(), row.kind.clone(), row.name.clone(), row.f4);
        let merged = bounded(&mut self.calls, key, || {
            ("-".to_owned(), "-".to_owned(), OVERFLOW.to_owned(), None)
        });
        if merged.n == 0 && merged.first.is_empty() {
            merged.role.clone_from(&row.role);
            merged.kind.clone_from(&row.kind);
            merged.name.clone_from(&row.name);
            merged.f4 = row.f4;
            merged.area.clone_from(&row.area);
            merged.expects.clone_from(&row.expects);
        }
        merged.n += row.n;
        for (outcome, n) in &row.out {
            add_bounded(&mut merged.out, outcome, *n, MAX_KEYS);
        }
        earlier(&mut merged.first, &row.first);
        later(&mut merged.last, &row.last);
        for (world, n) in &row.worlds {
            add_bounded(&mut merged.worlds, world, *n, MAX_WORLDS);
        }
        for shape in &row.shapes {
            if merged.shapes.contains(shape) {
                continue;
            }
            if merged.shapes.len() < MAX_SHAPES {
                merged.shapes.push(shape.clone());
            } else {
                merged.shapes_more += 1;
            }
        }
        merged.shapes_more += row.shapes_more;
        for (reason, n) in &row.reasons {
            add_bounded(&mut merged.reasons, reason, *n, MAX_REASONS);
        }
    }

    pub(crate) fn add_reply(&mut self, row: &ReplyRow) {
        let merged = bounded(&mut self.replies, row.ask.clone(), || OVERFLOW.to_owned());
        if merged.ask.is_empty() {
            merged.ask.clone_from(&row.ask);
        }
        merged.answered += row.answered;
        merged.refused += row.refused;
        merged.late += row.late;
        merged.never += row.never;
        merged.untracked += row.untracked;
        merged.ms.merge(&row.ms);
    }

    pub(crate) fn add_issue(&mut self, row: &IssueRow) {
        let key = (row.class.clone(), row.key.clone());
        let merged = bounded(&mut self.issues, key, || {
            (OVERFLOW.to_owned(), OVERFLOW.to_owned())
        });
        if merged.class.is_empty() {
            merged.class.clone_from(&row.class);
            merged.key.clone_from(&row.key);
        }
        merged.n += row.n;
        earlier(&mut merged.first, &row.first);
        later(&mut merged.last, &row.last);
    }

    /// Counts `n` of issue `class`/`key`, seen from `first` to `last`.
    pub(crate) fn issue(&mut self, class: &str, key: &str, n: u64, first: Minute, last: Minute) {
        if n == 0 {
            return;
        }
        self.add_issue(&IssueRow {
            class: class.to_owned(),
            key: key.to_owned(),
            n,
            first: first.to_string(),
            last: last.to_string(),
        });
    }

    pub(crate) fn add_usage(&mut self, row: &UsageRow) {
        let key = (row.what.clone(), row.key.clone(), row.world.clone());
        let merged = bounded(&mut self.usage, key, || {
            (OVERFLOW.to_owned(), OVERFLOW.to_owned(), None)
        });
        if merged.what.is_empty() {
            merged.what.clone_from(&row.what);
            merged.key.clone_from(&row.key);
            merged.world.clone_from(&row.world);
        }
        merged.n += row.n;
        merged.peak = merged.peak.max(row.peak);
    }

    pub(crate) fn add_hist(&mut self, name: &str, histogram: &Histogram) {
        if histogram.count == 0 {
            return;
        }
        match self.hist.get_mut(name) {
            Some(merged) => merged.merge(histogram),
            None => {
                self.hist.insert(name.to_owned(), histogram.clone());
            }
        }
    }

    /// Keeps `value`, the newest of its kind's ring.
    pub(crate) fn add_sample(&mut self, kind: &str, value: Value) {
        let ring = self.samples.entry(kind.to_owned()).or_default();
        ring.push_back(value);
        while ring.len() > ring_size(kind) {
            ring.pop_front();
        }
    }

    /// Adds every row of `other`.
    pub(crate) fn add(&mut self, other: &Self) {
        other.calls.values().for_each(|row| self.add_call(row));
        other.replies.values().for_each(|row| self.add_reply(row));
        other.issues.values().for_each(|row| self.add_issue(row));
        other.usage.values().for_each(|row| self.add_usage(row));
        for (name, histogram) in &other.hist {
            self.add_hist(name, histogram);
        }
        for (kind, ring) in &other.samples {
            for value in ring {
                self.add_sample(kind, value.clone());
            }
        }
    }

    /// Adds every row of `rows`.
    pub(crate) fn add_rows(&mut self, rows: &Rows) {
        rows.calls.iter().for_each(|row| self.add_call(row));
        rows.replies.iter().for_each(|row| self.add_reply(row));
        rows.issues.iter().for_each(|row| self.add_issue(row));
        rows.usage.iter().for_each(|row| self.add_usage(row));
        for (name, histogram) in &rows.hist {
            self.add_hist(name, histogram);
        }
        for (kind, values) in &rows.samples {
            for value in values {
                self.add_sample(kind, value.clone());
            }
        }
    }

    /// Adds what a tally counted, its refusals classed by `catalog`.
    pub(crate) fn add_delta(&mut self, delta: Delta, catalog: &Catalog) {
        for ((class, key), seen) in &delta.issues {
            self.issue(class, key, seen.n, seen.first, seen.last);
        }
        for (key, seen) in &delta.refusals {
            self.issue(
                catalog.refusal_class(key),
                key,
                seen.n,
                seen.first,
                seen.last,
            );
        }
        for ((what, key, world), (n, peak)) in &delta.usage {
            self.add_usage(&UsageRow {
                what: what.to_string(),
                key: key.to_string(),
                world: world.as_ref().map(ToString::to_string),
                n: *n,
                peak: *peak,
            });
        }
        for (name, histogram) in &delta.hist {
            self.add_hist(name, histogram);
        }
        for (kind, value) in delta.samples {
            self.add_sample(kind, value);
        }
    }

    pub(crate) fn rows(&self) -> Rows {
        Rows {
            calls: self.calls.values().cloned().collect(),
            replies: self.replies.values().cloned().collect(),
            issues: self.issues.values().cloned().collect(),
            usage: self.usage.values().cloned().collect(),
            hist: self.hist.clone(),
            samples: self
                .samples
                .iter()
                .map(|(kind, ring)| (kind.clone(), ring.iter().cloned().collect()))
                .collect(),
        }
    }
}

/// How often a key was counted, and from when to when.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Seen {
    pub(crate) n: u64,
    pub(crate) first: Minute,
    pub(crate) last: Minute,
}

impl Seen {
    fn count(entry: Option<&mut Self>, n: u64, at: Minute) -> Option<Self> {
        match entry {
            Some(seen) => {
                seen.n += n;
                seen.last = at;
                None
            }
            None => Some(Self {
                n,
                first: at,
                last: at,
            }),
        }
    }
}

type Name = Cow<'static, str>;

/// What one connection or world host counted since its last merge: troved's own words as keys,
/// most of them `'static`, so that counting allocates nothing once a key is there.
#[derive(Debug, Default)]
pub(crate) struct Delta {
    issues: HashMap<(Name, Name), Seen>,
    /// Refusals by `module::Type::Variant`, classed at the merge.
    refusals: HashMap<String, Seen>,
    /// `(what, key, world)` to the count and the peak.
    usage: HashMap<(Name, Name, Option<Name>), (u64, u64)>,
    hist: HashMap<&'static str, Histogram>,
    samples: Vec<(&'static str, Value)>,
}

impl Delta {
    /// Counts `n` of issue `class`/`key`.
    pub(crate) fn issue(&mut self, class: impl Into<Name>, key: impl Into<Name>, n: u64) {
        if n == 0 {
            return;
        }
        let key = (class.into(), key.into());
        let at = Minute::now();
        if let Some(seen) = Seen::count(self.issues.get_mut(&key), n, at) {
            self.issues.insert(key, seen);
        }
    }

    /// Counts a refusal by its key ([`refusal_key`]).
    pub(crate) fn refused(&mut self, key: String) {
        let at = Minute::now();
        if let Some(seen) = Seen::count(self.refusals.get_mut(&key), 1, at) {
            self.refusals.insert(key, seen);
        }
    }

    /// Adds `n` to the use count `what`/`key` in `world`, and keeps `peak` if it is higher.
    pub(crate) fn usage(
        &mut self,
        what: impl Into<Name>,
        key: impl Into<Name>,
        world: Option<Name>,
        n: u64,
        peak: u64,
    ) {
        let count = self
            .usage
            .entry((what.into(), key.into(), world))
            .or_default();
        count.0 += n;
        count.1 = count.1.max(peak);
    }

    /// Records `value` into histogram `name`.
    pub(crate) fn record(&mut self, name: &'static str, value: u64) {
        self.hist.entry(name).or_default().record(value);
    }

    /// Merges `histogram` into histogram `name`.
    pub(crate) fn merge_hist(&mut self, name: &'static str, histogram: &Histogram) {
        if histogram.count > 0 {
            self.hist.entry(name).or_default().merge(histogram);
        }
    }

    /// Keeps a sample of `kind`, at most a ring's worth until the merge.
    pub(crate) fn sample(&mut self, kind: &'static str, value: Value) {
        if self.samples.iter().filter(|(of, _)| *of == kind).count() >= ring_size(kind)
            && let Some(at) = self.samples.iter().position(|(of, _)| *of == kind)
        {
            self.samples.remove(at);
        }
        self.samples.push((kind, value));
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.issues.is_empty()
            && self.refusals.is_empty()
            && self.usage.is_empty()
            && self.hist.is_empty()
            && self.samples.is_empty()
    }
}

/// What one world host counts on its thread, given to the book once a second at the metrics
/// copy: never the book's lock on the tick. `None` in the host when telemetry is off.
#[derive(Debug)]
pub(crate) struct HostTally {
    pub(crate) delta: Delta,
    /// The players' acts by their world and feed (data/metrics.yaml's names), summed across
    /// players; the host names the worlds at the merge ([`HostTally::take_acts`]).
    acts: HashMap<(trove_store::WorldId, &'static str), u64>,
    /// When the host last sampled its players ([`HostTally::sample_due`]).
    sampled: Instant,
}

impl Default for HostTally {
    fn default() -> Self {
        Self {
            delta: Delta::default(),
            acts: HashMap::new(),
            sampled: Instant::now(),
        }
    }
}

impl HostTally {
    /// Counts `n` of act `act` in `world`: an add on the tick, never per account.
    pub(crate) fn act(&mut self, world: trove_store::WorldId, act: &'static str, n: u64) {
        *self.acts.entry((world, act)).or_default() += n;
    }

    /// The acts counted since the last call.
    pub(crate) fn take_acts(&mut self) -> Vec<((trove_store::WorldId, &'static str), u64)> {
        self.acts.drain().collect()
    }

    /// Adds `n` to the use `what`/`key` in `world`, keeping `peak` if it is higher.
    pub(crate) fn usage(
        &mut self,
        what: &'static str,
        key: impl Into<Name>,
        world: Option<String>,
        n: u64,
        peak: u64,
    ) {
        self.delta.usage(what, key, world.map(Cow::Owned), n, peak);
    }

    /// The time since the last sample of the players once `every` has passed, starting the next.
    pub(crate) fn sample_due(&mut self, every: Duration) -> Option<Duration> {
        let since = self.sampled.elapsed();
        (since >= every).then(|| {
            self.sampled = Instant::now();
            since
        })
    }

    /// Counts a refusal the host made, by its type and variant ([`refusal_key`]).
    pub(crate) fn refused<T: fmt::Debug>(&mut self, refusal: &T) {
        self.delta.refused(refusal_key(refusal));
    }

    /// Counts a desync of `kind`: something the client sent that the host set right.
    pub(crate) fn desync(&mut self, kind: &'static str) {
        self.delta.issue("desync", kind, 1);
    }

    /// Counts a panic the thread caught in `what` (`job:<label>`, `tick`, `flush` or `think`).
    pub(crate) fn panicked(&mut self, what: impl Into<Name>) {
        self.delta.issue("panic", what, 1);
    }

    /// Counts a think of `ms` over `slow_think_ms` by the phase that took most, and keeps its
    /// sample.
    pub(crate) fn slow_think(&mut self, phase: &'static str, ms: u64, sample: Value) {
        self.delta.issue("slow_think", phase, 1);
        self.delta.record("slow_think_ms", ms);
        self.delta.sample("slow_thinks", sample);
    }
}

/// A refusal's key, `module::Type::Variant`: the last two segments of its type's path, so that
/// same-named types of two modules stay apart, and the variant as its `Debug` writes it first.
/// Formatting stops at that first write, before any field: a refusal's fields may hold an
/// account, a name or a position, and its `Display` text is never read.
pub(crate) fn refusal_key<T: fmt::Debug>(refusal: &T) -> String {
    let path = std::any::type_name::<T>();
    let path = path.split('<').next().unwrap_or(path);
    let mut segments = path.rsplit("::");
    let ty = segments.next().unwrap_or(path);
    let ty = match segments.next() {
        Some(module) => format!("{module}::{ty}"),
        None => ty.to_owned(),
    };
    let mut first = FirstWrite::default();
    let _ = fmt::write(&mut first, format_args!("{refusal:?}"));
    let variant = first.0.unwrap_or_default();
    // A variant's name, never a number or text that a Debug may write first.
    let named = variant.starts_with(|c: char| c.is_ascii_uppercase())
        && variant
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_');
    if named {
        format!("{ty}::{variant}")
    } else {
        format!("{ty}::<custom>")
    }
}

/// A sink that keeps the first piece written to it and refuses the rest, which ends the
/// formatting there.
#[derive(Default)]
struct FirstWrite(Option<String>);

impl fmt::Write for FirstWrite {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if self.0.is_some() {
            return Err(fmt::Error);
        }
        self.0 = Some(text.to_owned());
        Err(fmt::Error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    mod first {
        #[derive(Debug)]
        pub(super) enum Refusal {
            #[allow(dead_code, reason = "only formatted")]
            Taken(String),
        }
    }

    mod second {
        #[derive(Debug)]
        pub(super) enum Refusal {
            #[allow(dead_code, reason = "only formatted")]
            Taken {
                by: String,
            },
            Busy,
        }
    }

    #[test]
    fn a_refusal_is_named_by_its_module_type_and_variant_and_never_by_its_fields() {
        let marker = "MARKER-ACCOUNT-1234".to_owned();
        let one = refusal_key(&first::Refusal::Taken(marker.clone()));
        let two = refusal_key(&second::Refusal::Taken { by: marker.clone() });
        assert_eq!(one, "first::Refusal::Taken");
        assert_eq!(two, "second::Refusal::Taken");
        assert_ne!(one, two, "same-named types of two modules stay apart");
        assert_eq!(refusal_key(&second::Refusal::Busy), "second::Refusal::Busy");
        // One of troved's own, with a field.
        let class = crate::world::host::ClassRefusal::UnknownNumber(987_654_321);
        assert_eq!(refusal_key(&class), "host::ClassRefusal::UnknownNumber");
        for key in [&one, &two, &refusal_key(&class)] {
            assert!(
                !key.contains("MARKER") && !key.contains("987654321"),
                "{key}"
            );
        }
        // Formatting stops at the first write: the field is never formatted.
        assert_eq!(refusal_key(&Loud), "tests::Loud::Variant");
        // A Debug that writes a value first is no variant's name.
        assert_eq!(refusal_key(&Numbered), "tests::Numbered::<custom>");
    }

    struct Loud;

    struct Numbered;

    impl fmt::Debug for Numbered {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("987654321")
        }
    }

    impl fmt::Debug for Loud {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("Variant")?;
            panic!("formatted past the first write");
        }
    }
}
