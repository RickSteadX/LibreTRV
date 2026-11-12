//! What a run comes to (design 8.2 and 8.3): summary.csv, a row per judged step, and report.md in
//! plain words: each column's limit and what ran out first, the steps, what worlds cost idle and
//! ground to make, the unit costs at the largest passing step, tier against flat, and the steps
//! to read with care.

use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::Serialize;
use trove_admin::results::Histogram;

use crate::folder::{self, RunFolder, RunRecord, SplitFrom};
use crate::judge::{Limits, Outcome, Summary, WorldRow};
use crate::plan::{CALIBRATION, Series};
use crate::run::{Kind, Phase};
use crate::units::cpu_list;

/// summary.csv's columns that name a step and its judgement; [`numbers`] gives the rest.
const KEYS: [&str; 7] = [
    "series",
    "W",
    "N",
    "per_world_max",
    "outcome",
    "tags",
    "failed_check",
];

/// report.md's table of the steps.
const TABLE: &str =
    "| column | players | outcome | tags | staleness p99 | store busy | first check off |
|---|---|---|---|---|---|---|";

/// A run as its folder holds it: run.json and the phases of steps.jsonl, with the lines of it
/// that could not be read (a driver killed while writing one) counted.
#[derive(Debug)]
pub struct Run {
    pub dir: PathBuf,
    pub record: RunRecord,
    pub phases: Vec<Phase>,
    pub unread: usize,
}

impl Run {
    /// Reads the run in `dir`; one that ended before its first phase has none.
    pub fn open(dir: &Path) -> Result<Self> {
        let RunFolder { dir, record } = RunFolder::open(dir)?;
        let text = std::fs::read_to_string(dir.join("steps.jsonl")).unwrap_or_default();
        let lines = text.lines().map(serde_json::from_str::<Phase>);
        let (phases, unread): (Vec<_>, Vec<_>) = lines.partition(Result::is_ok);
        Ok(Self {
            dir,
            record,
            phases: phases.into_iter().flatten().collect(),
            unread: unread.len(),
        })
    }

    /// Its folder's name, `<stamp>-<commit>`.
    pub fn name(&self) -> String {
        let name = self.dir.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }

    /// The steps that were judged, as they ran, with their steady windows.
    pub fn steps(&self) -> impl Iterator<Item = (&Phase, &Summary)> {
        let steps = self.phases.iter().filter(|phase| phase.kind == Kind::Step);
        steps.filter_map(|phase| Some((phase, phase.summary.as_ref()?)))
    }

    /// Its columns as they ran, each with its phases.
    pub fn columns(&self) -> Vec<(&str, Vec<&Phase>)> {
        let mut columns: Vec<(&str, Vec<&Phase>)> = Vec::new();
        for phase in &self.phases {
            match columns.last_mut() {
                Some((name, phases)) if *name == phase.column => phases.push(phase),
                _ => columns.push((&phase.column, vec![phase])),
            }
        }
        columns
    }
}

/// summary.csv's numbers of a step by `s`, its window or one of its thirds; none where nothing
/// was counted. Rates are per second, sizes in MiB.
pub fn numbers(s: &Summary) -> Vec<(&'static str, Option<f64>)> {
    let secs = s.wall_ns.max(1) as f64 / 1e9;
    let ms = |times: &Histogram, percent| times.percentile(percent).map(|t| t as f64 / 1e6);
    let pct = |share: Option<f64>| share.map(|share| 100.0 * share);
    let count = |count: u64| Some(count as f64);
    let per_player = |bytes: u64| Some(bytes as f64 / 1024.0 / secs / s.players.max(1) as f64);
    vec![
        ("samples", count(s.staleness.count)),
        ("stale_p50_ms", ms(&s.staleness, 50.0)),
        ("stale_p99_ms", ms(&s.staleness, 99.0)),
        ("relay_p99_ms", ms(&s.receipt, 99.0)),
        ("matched_pct", pct(ratio(s.receipt.count, s.transforms))),
        ("confirm_p99_ms", ms(&s.confirm, 99.0)),
        ("tick_wait_p99_ms", ms(&s.tick_wait, 99.0)),
        ("think_late_p99_ms", ms(&s.think_late, 99.0)),
        ("store_busy_wall_pct", pct(s.store_busy)),
        ("store_cpu_pct", pct(Some(s.store_cpu))),
        ("gen_ms_s", Some(s.made_ns as f64 / 1e6 / secs)),
        ("troved_cores", Some(s.troved_cpu)),
        ("tokio_cores", Some(s.tokio_cpu)),
        ("bench_cores", Some(s.bench_cpu)),
        ("troved_anon_mib", Some(mib(s.anon))),
        ("troved_mem_max_mib", Some(mib(s.memory_max))),
        ("deliveries_s", Some(s.frames as f64 / secs)),
        ("relays_s", Some(s.relays as f64 / secs)),
        ("delivery_ratio", ratio(s.velocities, s.expected_velocities)),
        ("lossy_drops", count(s.dropped)),
        ("ticks_dropped", count(s.ticks_dropped)),
        ("outbox_p95_frames", count(s.outbox_p95)),
        ("mobs_awake", count(s.mobs_awake)),
        (
            "login_p95_s",
            s.logins.percentile(95.0).map(|t| t as f64 / 1e9),
        ),
        ("disconnects", count(s.disconnects)),
        ("world_kib_s_per_player", per_player(s.world_bytes)),
        ("mapdata_kib_s_per_player", per_player(s.map_bytes)),
        ("closes", count(s.closed)),
        ("failed_logins", count(s.failed)),
        ("combat_hits", count(s.combat)),
    ]
}

/// summary.csv's [`KEYS`] of `step`.
fn keys(step: &Phase) -> [String; 7] {
    let judgement = step.judgement.as_ref();
    let first = judgement.and_then(|judgement| judgement.breaches.first());
    [
        word(step.series),
        step.worlds.to_string(),
        step.players.to_string(),
        step.players.div_ceil(step.worlds.max(1)).to_string(),
        judgement.map_or_else(String::new, |judgement| word(judgement.outcome)),
        tags(step).join(" "),
        first.map_or_else(String::new, |breach| breach.check.clone()),
    ]
}

/// A step's tags, its judgement's and `unstable` when its thirds' staleness p99s are more than
/// twofold apart.
fn tags(step: &Phase) -> Vec<String> {
    let mut tags = step.tags.clone();
    tags.extend(step.judgement.iter().flat_map(|j| j.tags.iter().cloned()));
    let thirds = step.thirds.iter();
    let p99s: Vec<u64> = thirds
        .filter_map(|t| t.staleness.percentile(99.0))
        .collect();
    if let (Some(low), Some(high)) = (p99s.iter().min(), p99s.iter().max())
        && *high > 2 * low
    {
        tags.push("unstable".to_owned());
    }
    tags
}

/// summary.csv: a header and a row per judged step.
pub fn csv(run: &Run) -> String {
    let names = numbers(&Summary::default())
        .into_iter()
        .map(|(name, _)| name);
    let header: Vec<&str> = KEYS.into_iter().chain(names).collect();
    let mut text = header.join(",") + "\n";
    for (step, window) in run.steps() {
        let values = numbers(window).into_iter();
        let values = values.map(|(_, value)| value.map_or_else(String::new, number));
        let row: Vec<String> = keys(step).into_iter().chain(values).collect();
        text += &(row.join(",") + "\n");
    }
    text
}

/// A column's limit by its steps: the most players a passing step held, or, when no step
/// failed, "≥ N, not reached" and what ended the ladder before a fail.
pub fn limit(phases: &[&Phase]) -> String {
    let at = |wanted: Outcome| phases.iter().filter(move |p| outcome(p) == Some(wanted));
    let held = at(Outcome::Pass).map(|p| p.players).max();
    let not_started = phases.iter().any(|p| p.kind == Kind::Setup && past_cap(p));
    match (held, at(Outcome::Fail).map(|p| p.players).min()) {
        (Some(held), Some(_)) => format!("{held} players"),
        (None, Some(failed)) => format!("under {failed} players"),
        (Some(held), None) => format!("≥ {held}, not reached{}", cut(phases, held)),
        (None, None) if not_started => "not started, past the time cap".to_owned(),
        (None, None) => format!("not known{}", cut(phases, 0)),
    }
}

/// What ended a ladder above `held` players before any step failed, if a step says.
fn cut(phases: &[&Phase], held: usize) -> String {
    let mut steps = phases.iter().filter(|p| p.kind == Kind::Step);
    let Some(step) = steps.find(|p| p.players > held && outcome(p) != Some(Outcome::Pass)) else {
        return String::new();
    };
    let why = match outcome(step) {
        Some(Outcome::Invalid) => "was invalid (the players' side)",
        Some(Outcome::Contended) => "was contended (the machine was busy)",
        Some(Outcome::NoData) => "had no data",
        None if past_cap(step) => "was past the time cap",
        _ => return String::new(),
    };
    format!("; the step at {} {why}", step.players)
}

/// Whether `phase` was not started for the time cap.
fn past_cap(phase: &Phase) -> bool {
    phase.tags.iter().any(|tag| tag == "past-cap")
}

/// report.md: the run in plain words.
pub fn markdown(run: &Run) -> String {
    let record = &run.record;
    let limits = record.limits.clone().unwrap_or_default();
    let name = run.name();
    let dirty = if record.dirty { " (with changes)" } else { "" };
    let took = record
        .took_s
        .map_or_else(|| "?".to_owned(), |s| number(s / 60.0));
    let split = record
        .split
        .map_or_else(|| "?".to_owned(), |split| split.to_string());
    let from = match record.split_from {
        Some(SplitFrom::Asked) => ", as asked",
        Some(SplitFrom::SmokeRun) => ", as the smoke run of this commit recommended",
        Some(SplitFrom::Default) => ", since no smoke run of this commit recommended one",
        None => "",
    };
    let ((troved, bench), (workers, players)) = (&record.cpus, record.workers);
    let mut out = vec![format!("# Benchmark run {name}\n")];
    out.push(format!(
        "The {} profile on commit {}{dirty} took {took} minutes and ended: {}. Split {split}{from}: \
         troved on CPU threads {} with {workers} tokio workers, the players on {} with \
         {players}. troved's caps: {}.",
        record.profile,
        record.commit,
        record.end.as_deref().unwrap_or("not recorded"),
        cpu_list(troved),
        cpu_list(bench),
        record.caps.0.join(", "),
    ));
    if let Some(recommended) = record.recommended_split {
        out.push(format!(
            "Its {CALIBRATION}-player step recommends {recommended} for later runs of this commit."
        ));
    }
    // Each column's start checks for them, and the sampler every 30 s.
    let during = run.steps().filter(|(_, s)| s.neighbours > 0);
    let during: Vec<String> =
        (during.map(|(step, _)| format!("{} at {}", step.column, step.players))).collect();
    if record.neighbours.is_empty() && during.is_empty() {
        out.push("Neither the game nor another troved ran beside it.".to_owned());
    }
    if !record.neighbours.is_empty() {
        let seen = record.neighbours.join("; ");
        out.push(format!("At a column's start, beside it ran: {seen}."));
    }
    if !during.is_empty() {
        out.push(format!(
            "The game or another troved ran during these steps: {}.",
            during.join(", ")
        ));
    }
    if run.unread > 0 {
        out.push(format!(
            "{} lines of steps.jsonl could not be read and are left out.",
            run.unread
        ));
    }

    out.push("\n## Limits\n".to_owned());
    for (column, phases) in run.columns() {
        out.push(sentence(column, &phases, workers, &limits));
    }
    out.push("\n## Steps\n".to_owned());
    out.push(TABLE.to_owned());
    for (step, s) in run.steps() {
        let [.., outcome, tags, check] = keys(step);
        let stale = or_dash(s.staleness.percentile(99.0).map(|t| t as f64 / 1e6), " ms");
        let busy = or_dash(s.store_busy.map(|busy| 100.0 * busy), " %");
        let (column, n) = (&step.column, step.players);
        out.push(format!(
            "| {column} | {n} | {outcome} | {tags} | {stale} | {busy} | {check} |"
        ));
    }
    out.push("\nEvery number of each step is in summary.csv.".to_owned());

    out.push("\n## Costs\n".to_owned());
    for (column, phases) in run.columns() {
        out.extend(costs(column, &phases));
    }
    let at_16 = |series: Series| {
        let steps = run.steps().filter(move |(step, _)| step.worlds == 16);
        steps.filter(move |(step, _)| step.series == series)
    };
    let flat = |n| at_16(Series::Flat).find(|(step, _)| step.players == n);
    let both = at_16(Series::Tier).filter_map(|(t, s)| Some((t.players, s, flat(t.players)?.1)));
    if let Some((n, tier, flat)) = both.last() {
        let busy = |s: &Summary| or_dash(s.store_busy.map(|busy| 100.0 * busy), " %");
        out.push(format!(
            "- At 16 worlds and {n} players, what mobs and ground add: the world thread busy {} \
             in tier worlds against {} in flat ones, troved's anonymous memory {} MiB against {}.",
            busy(tier),
            busy(flat),
            number(mib(tier.anon)),
            number(mib(flat.anon)),
        ));
    }

    out.push("\n## Steps to read with care\n".to_owned());
    let apart = run.phases.iter().filter(|phase| phase.kind == Kind::Step);
    let apart: Vec<String> = apart.filter_map(why_apart).collect();
    out.extend(if apart.is_empty() {
        vec!["None.".to_owned()]
    } else {
        apart
    });
    let combat: u64 = run.steps().map(|(_, s)| s.combat).sum();
    if combat > 0 {
        out.push(format!(
            "\nThe players were hit, had their health set or were teleported {combat} times, \
             where the walk keeps them out of combat."
        ));
    }
    out.push(format!(
        "\nYour troved has a tokio worker for each CPU thread of its machine, where the bench \
         gave its troved {workers}. A world's thread is the same everywhere (one a world when \
         the store is a file), so limits a world thread set carry over, and those of troved's \
         connection threads are lower bounds."
    ));
    out.join("\n") + "\n"
}

/// The thread a step's busy share is of: the world thread, or the busiest of troved's world
/// threads, one a world.
fn thread_of(s: &Summary) -> &'static str {
    if s.world_cpu > 0.0 {
        "the busiest world thread"
    } else {
        "the world thread"
    }
}

/// A column's limit and, at its first failing step, which check failed and what ran out first
/// by the step's signature (design 8.3).
fn sentence(column: &str, phases: &[&Phase], workers: usize, limits: &Limits) -> String {
    let (worlds, series) = (phases[0].worlds, word(phases[0].series));
    let plural = if worlds == 1 { "" } else { "s" };
    let mut text = format!(
        "- {column}, {worlds} {series} world{plural}: {}.",
        limit(phases)
    );
    let failing = phases
        .iter()
        .find(|phase| outcome(phase) == Some(Outcome::Fail));
    let Some((step, s)) = failing.and_then(|step| Some((step, step.summary.as_ref()?))) else {
        return text;
    };
    let breach = step.judgement.as_ref().and_then(|j| j.breaches.first());
    let busy = s.store_busy.unwrap_or(0.0);
    let making = s.made_ns as f64 / s.wall_ns.max(1) as f64;
    let kinds = s.store_time.iter();
    let top = kinds.filter(|(kind, _)| !kind.starts_with("think: "));
    let top = top.max_by_key(|(_, time)| **time);
    let (top, most) = top.map_or(("", 0), |(kind, time)| (kind.as_str(), *time));
    // The world thread's checks, or its busy share past the judge's limits.
    let world_check = [
        "store busy",
        "store busy p95",
        "tick wait",
        "think lateness",
    ];
    let world_check = breach.is_some_and(|breach| world_check.contains(&breach.check.as_str()));
    let busy_p95 = s.store_busy_p95.unwrap_or(0.0);
    let world_thread = busy >= limits.store_busy_pct / 100.0
        || busy_p95 >= limits.store_busy_p95_pct / 100.0
        || (world_check && busy >= 0.8);
    let cause = if s.high > 0 || s.memory_max as f64 >= 0.9 * limits.memory_max as f64 {
        format!(
            "troved's memory was near its cap, at {} MiB",
            number(mib(s.memory_max))
        )
    } else if s.ground_cpu == 0.0 && busy >= 0.5 && making >= busy / 2.0 {
        format!(
            "the world thread spent {:.0} % of its time making ground",
            100.0 * making
        )
    } else if world_thread {
        let busy_ns = s.threads_busy_ns.max(s.store_busy_ns);
        let share = 100.0 * most as f64 / busy_ns.max(1) as f64;
        let busy = 100.0 * busy;
        let thread = thread_of(s);
        format!("{thread} was busy {busy:.0} % of the time, {share:.0} % of it on {top}")
    } else if s.tokio_cpu >= 0.9 * workers as f64 {
        let cores = number(s.tokio_cpu);
        let thread = thread_of(s);
        format!(
            "troved's connection threads used {cores} of their {workers} cores while {thread} \
             had room"
        )
    } else if s.dropped + s.replaced > 0 {
        "outboxes filled while troved's CPUs had room, which is UNKNOWN on loopback".to_owned()
    } else {
        "what ran out is UNKNOWN".to_owned()
    };
    let stale = or_dash(s.staleness.percentile(99.0).map(|t| t as f64 / 1e9), " s");
    text += &format!(
        " At {} players {} failed first: {cause}; 99 % of what players saw of each other was \
         under {stale} old (normal is about 1.3 s).",
        step.players,
        breach.map_or("a check", |breach| breach.check.as_str()),
    );
    text
}

/// What a column's worlds cost idle, its ground to make, and its players at its largest passing
/// step, as plain ratios.
fn costs(column: &str, phases: &[&Phase]) -> Vec<String> {
    let window = |kind| phases.iter().find(|p| p.kind == kind)?.summary.as_ref();
    let per = |part: f64, whole: f64| or_dash((whole > 0.0).then(|| part / whole), "");
    let mut lines = Vec::new();
    let worlds = phases[0].worlds as f64;
    if let (Some(fresh), Some(used)) = (window(Kind::BaselineFresh), window(Kind::BaselineUsed)) {
        let ms = |s: &Summary| or_dash(s.store_busy.map(|busy| 1e3 * busy / worlds), " ms");
        lines.push(format!(
            "- {column} idle: the world thread busy {} a second a world when fresh and {} when \
             used; troved's anonymous memory {} MiB fresh and {} MiB used.",
            ms(fresh),
            ms(used),
            number(mib(fresh.anon)),
            number(mib(used.anon)),
        ));
    }
    let explore = phases.iter().find(|p| p.kind == Kind::Explore);
    if let Some((explorers, s)) = explore.and_then(|p| Some((p.players, p.summary.as_ref()?))) {
        let made = s.worlds.iter().map(|world| world.columns_made).sum::<u64>() as f64;
        let secs = s.wall_ns as f64 / 1e9;
        let each = |w: &WorldRow| ratio(w.made_ns, w.columns_made).map(|ns| ns / 1e6);
        let tiers = by_tier(s, |w| or_dash(each(w), " ms"));
        lines.push(format!(
            "- {column} ground: {made} columns made in {} s, {} ms each on {}{tiers}, {} a second \
             an explorer.",
            number(secs),
            per(s.made_ns as f64 / 1e6, made),
            if s.ground_cpu > 0.0 {
                "the ground threads"
            } else {
                "the world thread"
            },
            per(made, secs * explorers as f64),
        ));
    }
    let passed = phases.iter().filter(|p| outcome(p) == Some(Outcome::Pass));
    let passed = passed.max_by_key(|p| p.players);
    let Some((step, s)) = passed.and_then(|p| Some((p, p.summary.as_ref()?))) else {
        return lines;
    };
    let (n, secs) = (step.players as f64, s.wall_ns.max(1) as f64 / 1e9);
    let ticks_us = s.store_time.get("ticks").copied().unwrap_or(0) as f64 / 1e3;
    let world_us = s.worlds.iter().map(|w| w.tick_ns).sum::<u64>() as f64 / 1e3;
    let world_ticks = s.worlds.iter().map(|w| w.ticks).sum::<u64>() as f64;
    let pairs: u64 = s
        .worlds
        .iter()
        .map(|w| w.players * w.players.saturating_sub(1))
        .sum();
    let fresh = window(Kind::BaselineFresh).map_or(0, |fresh| fresh.anon);
    let each = |w: &WorldRow| ratio(w.tick_ns, w.ticks).map(|ns| ns / 1e3);
    let tiers = by_tier(s, |w| or_dash(each(w), " µs"));
    lines.push(format!(
        "- {column} at {} players: the world thread {} µs a movement tick, {} µs a movement relay \
         and {} µs a world tick{tiers}; troved's connection threads {} µs a frame handed out and \
         {} ms a second a player; the players {} µs a frame received; {} MiB of troved's memory a \
         player; {} movement relays a second against the model's {} (5 × Σ n(n − 1)); {} \
         transforms received a movement tick.",
        step.players,
        per(ticks_us, s.ticks as f64),
        per(ticks_us, s.relays as f64),
        per(world_us, world_ticks),
        per(s.tokio_cpu * secs * 1e6, s.frames as f64),
        per(s.tokio_cpu * 1e3, n),
        per(s.bench_cpu * secs * 1e6, s.world_frames as f64),
        per(mib(s.anon.saturating_sub(fresh)), n),
        number(s.relays as f64 / secs),
        5 * pairs,
        per(s.transforms as f64, s.ticks as f64),
    ));
    lines
}

/// Why `step` is to be read with care: invalid, contended, no data, not run, or tagged; none for
/// a plain pass or fail.
fn why_apart(step: &Phase) -> Option<String> {
    let tags = tags(step);
    let judgement = step.judgement.as_ref();
    let plain = judgement.is_some_and(|j| matches!(j.outcome, Outcome::Pass | Outcome::Fail));
    if plain && tags.is_empty() {
        return None;
    }
    let outcome = judgement.map_or_else(|| "not run".to_owned(), |j| word(j.outcome));
    let breaches = judgement.into_iter().flat_map(|j| &j.breaches);
    let breaches = breaches.map(|b| {
        let (value, limit) = (number(b.value), number(b.limit));
        format!("{} {value} against {limit}", b.check)
    });
    let no_data = judgement.into_iter().flat_map(|j| &j.no_data);
    let no_data = no_data.map(|check| format!("{check}: no data"));
    let why: Vec<String> = breaches.chain(no_data).collect();
    let (column, n, tags, why) = (&step.column, step.players, or_none(&tags), or_none(&why));
    Some(format!(
        "- {column} at {n} players: {outcome}; tags {tags}; {why}"
    ))
}

/// `cost` of each tier world of `s`, as " (by tier, 0: X, 1: Y)" when it has more than one.
fn by_tier(s: &Summary, cost: impl Fn(&WorldRow) -> String) -> String {
    let tiers = s.worlds.iter();
    let tiers: Vec<String> = tiers
        .filter_map(|w| Some(format!("{}: {}", w.tier?, cost(w))))
        .collect();
    if tiers.len() > 1 {
        format!(" (by tier, {})", tiers.join(", "))
    } else {
        String::new()
    }
}

/// Writes summary.csv and report.md into the run's folder; gives report.md's path.
pub fn write(run: &Run) -> Result<PathBuf> {
    folder::write_private(&run.dir.join("summary.csv"), &csv(run))?;
    let path = run.dir.join("report.md");
    folder::write_private(&path, &markdown(run))?;
    Ok(path)
}

fn outcome(phase: &Phase) -> Option<Outcome> {
    phase.judgement.as_ref().map(|judgement| judgement.outcome)
}

/// The word serde gives `value`, an enum of kebab-case names.
pub(crate) fn word(value: impl Serialize) -> String {
    let value = serde_json::to_value(value).unwrap_or_default();
    value.as_str().unwrap_or_default().to_owned()
}

/// `value` to two decimals at most, never "-0".
pub(crate) fn number(value: f64) -> String {
    ((value * 100.0).round() / 100.0 + 0.0).to_string()
}

/// `value` and its unit, or a dash.
pub(crate) fn or_dash(value: Option<f64>, unit: &str) -> String {
    value.map_or_else(|| "-".to_owned(), |value| number(value) + unit)
}

fn or_none(words: &[String]) -> String {
    if words.is_empty() {
        "none".to_owned()
    } else {
        words.join(", ")
    }
}

fn ratio(part: u64, whole: u64) -> Option<f64> {
    (whole > 0).then(|| part as f64 / whole as f64)
}

fn mib(bytes: u64) -> f64 {
    bytes as f64 / f64::from(1 << 20)
}
