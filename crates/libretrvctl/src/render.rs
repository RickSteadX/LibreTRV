//! Human-readable output: aligned tables and one-line summaries.

use std::fmt::Write as _;
use std::io::{self, Write};

use libretrv_admin::results::{
    AccountSummary, ApplyReport, AuditEntry, ClassProgress, ClassProgressReport, ClubReport,
    ClubSummary, CollectionListReport, CollectionReport, CornerstoneImported, DungeonList,
    DungeonPlaced, DungeonSummary, Given, HeldItem, Histogram, ImportStatus, InventoryReport,
    ItemMatch, ItemMatches, MadeItem, MasteryProgress, MasteryReport, MessageCount, Metrics,
    NetBytes, NetReport, ObjectPlaced, OutboxCounts, PendingLogin, ProfileResetReport,
    ProtectedArea, PuppetStatus, ServerStatus, TelemetryReport, WorldAssignment,
    WorldProtectionReport, WorldPvpReport, WorldRegenReport, WorldResetReport, WorldSummary,
    WorldTravel, ZoneReport,
};
use libretrv_admin::results::{
    DetachedClub, GearRestatReport, ListingCancelled, ListingReport, PurgedClub, TradePostReport,
};
use libretrv_admin::{BenchStatus, ListingStateName};

/// Message names `puppet status` lists, most received first.
const TOP_RECEIVED: usize = 15;

/// Jobs `server metrics` lists, the most time first.
const TOP_JOBS: usize = 12;

/// Bidirectional overrides and isolates, which reorder what a terminal shows.
fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Escapes control and bidirectional-override characters.
pub(crate) fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control() || is_bidi_control(c) {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

/// Escapes, as `\uXXXX`, what serialized JSON may still carry raw after serde_json (which escapes
/// only C0 controls): DEL, C1 controls and bidirectional controls. Outside strings JSON is
/// ASCII without such characters, so the document keeps its meaning.
pub(crate) fn terminal_safe_json(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    for c in json.chars() {
        if ('\u{7f}'..='\u{9f}').contains(&c) || is_bidi_control(c) {
            // All of them are in the Basic Multilingual Plane: four hex digits suffice.
            let _ = write!(out, "\\u{:04x}", u32::from(c));
        } else {
            out.push(c);
        }
    }
    out
}

fn or_dash(value: Option<impl ToString>) -> String {
    value.map_or_else(|| "-".to_owned(), |value| value.to_string())
}

fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

fn on_off(value: bool) -> &'static str {
    if value { "on" } else { "off" }
}

/// When the player sees a change: now when online, else at its next login.
fn when_seen(online: bool) -> &'static str {
    if online {
        "its player sees it now"
    } else {
        "stored for its next login"
    }
}

/// `3d 4h 5m`, `4h 5m 6s`, `5m 6s` or `6s`.
fn duration(total_seconds: u64) -> String {
    let days = total_seconds / 86_400;
    let hours = total_seconds / 3_600 % 24;
    let minutes = total_seconds / 60 % 60;
    let seconds = total_seconds % 60;
    if days > 0 {
        format!("{days}d {hours}h {minutes}m")
    } else if hours > 0 {
        format!("{hours}h {minutes}m {seconds}s")
    } else if minutes > 0 {
        format!("{minutes}m {seconds}s")
    } else {
        format!("{seconds}s")
    }
}

/// A table with `N` columns, padded to the widest cell; right-aligned columns hold numbers.
struct Table<const N: usize> {
    header: [&'static str; N],
    right: [bool; N],
    rows: Vec<[String; N]>,
}

impl<const N: usize> Table<N> {
    fn new(header: [&'static str; N]) -> Self {
        Self {
            header,
            right: [false; N],
            rows: Vec::new(),
        }
    }

    fn right_aligned(mut self, columns: &[usize]) -> Self {
        for &column in columns {
            if let Some(right) = self.right.get_mut(column) {
                *right = true;
            }
        }
        self
    }

    fn row(&mut self, cells: [String; N]) {
        self.rows.push(cells.map(|cell| clean(&cell)));
    }

    fn write(&self, out: &mut dyn Write) -> io::Result<()> {
        let mut widths = self.header.map(|title| title.chars().count());
        for row in &self.rows {
            for (width, cell) in widths.iter_mut().zip(row) {
                *width = (*width).max(cell.chars().count());
            }
        }
        self.write_line(out, &self.header.map(str::to_owned), &widths)?;
        for row in &self.rows {
            self.write_line(out, row, &widths)?;
        }
        Ok(())
    }

    fn write_line(
        &self,
        out: &mut dyn Write,
        cells: &[String; N],
        widths: &[usize; N],
    ) -> io::Result<()> {
        let mut line = String::new();
        for (column, (cell, width)) in cells.iter().zip(widths).enumerate() {
            if column > 0 {
                line.push_str("  ");
            }
            let padding = " ".repeat(width.saturating_sub(cell.chars().count()));
            if self.right[column] {
                line.push_str(&padding);
                line.push_str(cell);
            } else {
                line.push_str(cell);
                line.push_str(&padding);
            }
        }
        writeln!(out, "{}", line.trim_end())
    }
}

/// `status`.
pub(crate) fn status(out: &mut dyn Write, status: &ServerStatus) -> io::Result<()> {
    writeln!(
        out,
        "trvd {}, up {}, protocol profile {}",
        clean(&status.version),
        duration(status.uptime_s),
        clean(&or_dash(status.build_profile.as_deref()))
    )?;
    let roles = if status.roles.is_empty() {
        "-".to_owned()
    } else {
        clean(&status.roles.join(", "))
    };
    writeln!(out, "roles: {roles}")?;
    if status.sessions.is_empty() {
        return writeln!(out, "no players connected");
    }
    let mut table = Table::new(["ACCOUNT", "WORLD", "CONNECTED SINCE"]);
    for session in &status.sessions {
        table.row([
            session.account.to_string(),
            or_dash(session.world.as_deref()),
            session.connected_since.to_string(),
        ]);
    }
    table.write(out)
}

/// `1.2 KiB`: bytes for a person, in binary units.
fn bytes(count: u64) -> String {
    const UNITS: [&str; 5] = ["KiB", "MiB", "GiB", "TiB", "PiB"];
    if count < 1024 {
        return format!("{count} B");
    }
    let mut value = count as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// `in / out`.
fn both(moved: NetBytes, unit: fn(u64) -> String) -> String {
    format!("{} / {}", unit(moved.inbound), unit(moved.outbound))
}

/// `net`: each player's bytes, rates, round trip and resends, then the totals and the budget.
pub(crate) fn net(out: &mut dyn Write, report: &NetReport) -> io::Result<()> {
    let rate = |count: u64| format!("{}/s", bytes(count));
    if report.players.is_empty() {
        writeln!(out, "no players connected")?;
    } else {
        let mut table = Table::new([
            "ACCOUNT",
            "WORLD",
            "CONNS",
            "IN / OUT",
            "RATE IN / OUT",
            "RTT",
            "RESENT",
        ]);
        for player in &report.players {
            let rtt = match (player.rtt_ms, player.rttvar_ms) {
                (Some(rtt), Some(var)) => format!("{rtt:.0} ±{var:.0} ms"),
                (Some(rtt), None) => format!("{rtt:.0} ms"),
                _ => "-".to_owned(),
            };
            table.row([
                player.account.to_string(),
                clean(&or_dash(player.world.as_deref())),
                player.connections.to_string(),
                both(player.bytes, bytes),
                both(player.rate, rate),
                rtt,
                or_dash(
                    player
                        .retransmit_percent
                        .map(|share| format!("{share:.1} %")),
                ),
            ]);
        }
        table.write(out)?;
    }
    if report.anonymous > 0 {
        writeln!(out, "{} connection(s) not logged in", report.anonymous)?;
    }
    writeln!(
        out,
        "since start ({}): in / out {}, now {}",
        duration(report.uptime_s),
        both(report.total, bytes),
        both(report.rate, rate)
    )?;
    writeln!(
        out,
        "today ({} UTC): in / out {}",
        clean(&report.day),
        both(report.today, bytes)
    )?;
    match &report.budget {
        None => writeln!(out, "budget: none (network.budget)"),
        Some(budget) => {
            let share = budget.used as f64 * 100.0 / budget.bytes.max(1) as f64;
            let projected = budget.projected as f64 * 100.0 / budget.bytes.max(1) as f64;
            writeln!(
                out,
                "budget: {} of {} this {} ({share:.0} %), projected {} ({projected:.0} %) by {}",
                bytes(budget.used),
                bytes(budget.bytes),
                clean(&budget.period),
                bytes(budget.projected),
                budget.ends
            )
        }
    }
}

/// `server metrics`: the store thread's work and each world's since trvd started.
pub(crate) fn metrics(out: &mut dyn Write, metrics: &Metrics) -> io::Result<()> {
    let store = &metrics.store;
    let busy = store.busy_ns() as f64 / store.at_ns.max(1) as f64 * 100.0;
    writeln!(
        out,
        "world thread: busy {busy:.1} % of {}; {} items waiting, {} at most in its last second; \
         {} thinks over 40 ms late",
        duration(store.at_ns / 1_000_000_000),
        store.queue_depth,
        store.queue_max,
        store.think_overruns
    )?;
    if store.age_ms > 2_000 {
        let held = store.age_ms / 1_000;
        writeln!(
            out,
            "these numbers are {held} s old: one item holds the thread"
        )?;
    }
    let header = ["WORK", "COUNT", "TOTAL S", "P50 MS", "P99 MS", "MAX MS"];
    let phases = &store.think_phases;
    let mut table = Table::new(header).right_aligned(&[1, 2, 3, 4, 5]);
    for (work, times) in [
        ("jobs", &store.job),
        ("movement ticks", &store.tick),
        ("thinks", &store.think),
        ("edit writes", &store.flush),
        ("think: inbox", &phases.inbox),
        ("think: worlds", &phases.worlds),
        ("think: route", &phases.route),
        ("think: flush", &phases.flush),
        ("tick waits", &store.tick_wait),
        ("think lateness", &store.think_late),
    ] {
        table.row(times_row(work, times));
    }
    table.write(out)?;
    let mut jobs: Vec<_> = store.jobs.iter().collect();
    jobs.sort_by_key(|(_, times)| std::cmp::Reverse(times.sum));
    let header = ["JOB", "COUNT", "TOTAL S", "P50 MS", "P99 MS", "MAX MS"];
    let mut table = Table::new(header).right_aligned(&[1, 2, 3, 4, 5]);
    for (label, times) in jobs.into_iter().take(TOP_JOBS) {
        table.row(times_row(label.trim_end_matches("::{{closure}}"), times));
    }
    writeln!(out)?;
    table.write(out)?;
    let round_trip = (metrics.map_echoes > 0).then(|| {
        let ms = metrics.map_round_trip_ns as f64 / metrics.map_echoes as f64 / 1e6;
        format!("{ms:.1} ms")
    });
    writeln!(
        out,
        "\nnot queued, with 32 of their connection's waiting: {} movement ticks, {} action \
         relays; map-data pings took {} on average",
        store.ticks_dropped,
        store.relays_dropped,
        or_dash(round_trip)
    )?;
    let header = [
        "WORLD", "TIER", "PLAYERS", "MOBS", "TICK MS", "FRAMES", "RELAYS", "REPLACED", "DROPPED",
        "CLOSED", "COLUMNS", "MADE",
    ];
    let mut table = Table::new(header).right_aligned(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
    for world in &metrics.worlds {
        let sent = &world.traffic;
        let both = |count: fn(&OutboxCounts) -> u64| count(&sent.world) + count(&sent.map);
        let tick = world.tick_ns as f64 / world.ticks.max(1) as f64 / 1e6;
        table.row([
            world.name.clone(),
            or_dash(world.tier),
            world.players.to_string(),
            format!("{} awake of {}", world.mobs_awake, world.mobs),
            format!("{tick:.2}"),
            both(|counts| counts.frames).to_string(),
            sent.relays.to_string(),
            both(|counts| counts.replaced).to_string(),
            both(|counts| counts.dropped).to_string(),
            both(|counts| counts.closed).to_string(),
            sent.columns.to_string(),
            world.columns_made.to_string(),
        ]);
    }
    writeln!(out)?;
    table.write(out)
}

/// `telemetry`: the window's summary, then the section asked for.
pub(crate) fn telemetry(out: &mut dyn Write, report: &TelemetryReport) -> io::Result<()> {
    let summary = &report.summary;
    let from = report.from.as_deref().unwrap_or("the first record");
    writeln!(
        out,
        "telemetry from {from} to {}: {} run(s), {} minutes in {} record(s)",
        report.to, summary.runs, summary.minutes, summary.records
    )?;
    let ms = |ns: Option<u64>| or_dash(ns.map(|ns| format!("{:.2} ms", ns as f64 / 1e6)));
    writeln!(
        out,
        "sessions {} (length p50 {}, p90 {}); think p99 {} (worst thread {}); crash suspects {}; \
         desyncs {}",
        summary.sessions,
        or_dash(summary.session_p50_s.map(duration)),
        or_dash(summary.session_p90_s.map(duration)),
        ms(summary.think_p99_ns),
        ms(summary.think_p99_worst_ns),
        summary.crash_suspects,
        summary.desyncs
    )?;
    if !summary.peak_players.is_empty() {
        let peaks: Vec<String> = summary
            .peak_players
            .iter()
            .map(|(world, peak)| format!("{world} {peak}"))
            .collect();
        writeln!(out, "most players in one world: {}", peaks.join(", "))?;
    }
    if summary.stalls > 0 {
        writeln!(out, "stalls: {}", summary.stalls)?;
    }
    let peaks = |rows: &[libretrv_admin::results::UsageRow]| -> Vec<String> {
        rows.iter()
            .map(|row| format!("{} {}", clean(&row.key), row.peak))
            .collect()
    };
    if !summary.largest_frames.is_empty() {
        let frames = peaks(&summary.largest_frames).join(", ");
        writeln!(out, "largest frames (bytes): {frames}")?;
    }
    if !summary.longest_lists.is_empty() {
        let lists = peaks(&summary.longest_lists).join(", ");
        writeln!(out, "longest lists (elements): {lists}")?;
    }
    if report.skipped_lines > 0 {
        writeln!(
            out,
            "{} line(s) of the files did not read",
            report.skipped_lines
        )?;
    }
    writeln!(out, "\n{} call kind(s) left unanswered", summary.unanswered)?;
    if !summary.top_unanswered.is_empty() {
        calls_table(out, &summary.top_unanswered)?;
    }
    if !summary.top_issues.is_empty() {
        writeln!(out, "\ntop issues")?;
        issues_table(out, &summary.top_issues)?;
    }
    match report.section.as_str() {
        "calls" => {
            writeln!(out, "\ncalls")?;
            calls_table(out, &report.calls)?;
            if !report.replies.is_empty() {
                let header = [
                    "ASKED", "ANSWERED", "REFUSED", "LATE", "NEVER", "P50 MS", "P99 MS",
                ];
                let mut table = Table::new(header).right_aligned(&[1, 2, 3, 4, 5, 6]);
                for row in &report.replies {
                    table.row([
                        row.ask.clone(),
                        row.answered.to_string(),
                        row.refused.to_string(),
                        row.late.to_string(),
                        row.never.to_string(),
                        or_dash(row.ms.percentile(50.0)),
                        or_dash(row.ms.percentile(99.0)),
                    ]);
                }
                writeln!(out)?;
                table.write(out)?;
            }
            if !report.unseen.is_empty() {
                writeln!(out, "\nnever seen in the window: {}", report.unseen.len())?;
                for call in &report.unseen {
                    writeln!(out, "  {}", clean(call))?;
                }
            }
        }
        "issues" => {
            writeln!(out, "\nissues")?;
            issues_table(out, &report.issues)?;
            for (kind, samples) in &report.samples {
                writeln!(out, "\n{} sample(s) of {}", samples.len(), clean(kind))?;
                for sample in samples {
                    writeln!(out, "  {}", terminal_safe_json(&sample.to_string()))?;
                }
            }
        }
        "usage" => {
            writeln!(out, "\nuse")?;
            let mut table =
                Table::new(["WHAT", "KEY", "WORLD", "COUNT", "PEAK"]).right_aligned(&[3, 4]);
            for row in &report.usage {
                // Player time (`player_s`, `biome_s`, `class_s`) is counted in seconds.
                let count = if row.what.ends_with("_s") {
                    format!("{} min", row.n / 60)
                } else {
                    row.n.to_string()
                };
                table.row([
                    row.what.clone(),
                    row.key.clone(),
                    or_dash(row.world.as_deref()),
                    count,
                    row.peak.to_string(),
                ]);
            }
            table.write(out)?;
            let header = ["HISTOGRAM", "COUNT", "P50", "P90", "P99", "MAX"];
            let mut table = Table::new(header).right_aligned(&[1, 2, 3, 4, 5]);
            for (name, hist) in &report.hist {
                table.row([
                    name.clone(),
                    hist.count.to_string(),
                    or_dash(hist.percentile(50.0)),
                    or_dash(hist.percentile(90.0)),
                    or_dash(hist.percentile(99.0)),
                    hist.max.to_string(),
                ]);
            }
            writeln!(out)?;
            table.write(out)?;
        }
        _ => {}
    }
    Ok(())
}

fn calls_table(out: &mut dyn Write, calls: &[libretrv_admin::results::CallRow]) -> io::Result<()> {
    let header = [
        "CONN", "KIND", "NAME", "F4", "AREA", "EXPECTS", "COUNT", "OUTCOMES", "LAST",
    ];
    let mut table = Table::new(header).right_aligned(&[3, 6]);
    for row in calls {
        let outcomes: Vec<String> = row
            .out
            .iter()
            .map(|(out, n)| format!("{out} {n}"))
            .collect();
        table.row([
            row.role.clone(),
            row.kind.clone(),
            row.name.clone(),
            or_dash(row.f4),
            row.area.clone(),
            // The official server answered it: first among the unanswered.
            if row.officially_answered {
                format!("{}, official", row.expects)
            } else {
                row.expects.clone()
            },
            row.n.to_string(),
            outcomes.join(", "),
            row.last.clone(),
        ]);
    }
    table.write(out)?;
    // trvd's own reasons for the calls it ignored, too long for a column.
    let noted: Vec<_> = calls.iter().filter(|row| !row.reasons.is_empty()).collect();
    if !noted.is_empty() {
        writeln!(out, "\nreasons trvd gave")?;
    }
    for row in noted {
        let reasons: Vec<String> = row
            .reasons
            .iter()
            .map(|(reason, n)| format!("{reason} {n}"))
            .collect();
        writeln!(
            out,
            "  {}: {}",
            clean(&row.name),
            clean(&reasons.join("; "))
        )?;
    }
    Ok(())
}

fn issues_table(
    out: &mut dyn Write,
    issues: &[libretrv_admin::results::IssueRow],
) -> io::Result<()> {
    let mut table = Table::new(["CLASS", "KEY", "COUNT", "FIRST", "LAST"]).right_aligned(&[2]);
    for row in issues {
        table.row([
            row.class.clone(),
            row.key.clone(),
            row.n.to_string(),
            row.first.clone(),
            row.last.clone(),
        ]);
    }
    table.write(out)
}

/// A row of [`metrics`]: the work, how many, their total in seconds, and times in milliseconds.
fn times_row(work: &str, times: &Histogram) -> [String; 6] {
    let ms = |ns: Option<u64>| or_dash(ns.map(|ns| format!("{:.2}", ns as f64 / 1e6)));
    [
        work.to_owned(),
        times.count.to_string(),
        format!("{:.2}", times.sum as f64 / 1e9),
        ms(times.percentile(50.0)),
        ms(times.percentile(99.0)),
        ms((times.count > 0).then_some(times.max)),
    ]
}

/// `account list`.
pub(crate) fn accounts(out: &mut dyn Write, accounts: &[AccountSummary]) -> io::Result<()> {
    if accounts.is_empty() {
        return writeln!(out, "no accounts");
    }
    let mut table = Table::new([
        "ID",
        "LABEL",
        "LOGIN",
        "GLYPH ID",
        "ALLOWED",
        "IMPORT",
        "IMPORTED AT",
    ]);
    for account in accounts {
        table.row([
            account.id.to_string(),
            or_dash(account.label.as_deref()),
            or_dash(account.login.as_deref()),
            account.masked_glyph_id.clone(),
            yes_no(account.allowed).to_owned(),
            account.import_state.to_string(),
            or_dash(account.imported_at),
        ]);
    }
    table.write(out)
}

/// `account allow`, `account deny`, `account allow-pending`.
pub(crate) fn account_change(out: &mut dyn Write, account: &AccountSummary) -> io::Result<()> {
    writeln!(
        out,
        "{} {}: Glyph id {}, import {}",
        if account.allowed { "allowed" } else { "denied" },
        clean(&account.account_label().to_string()),
        clean(&account.masked_glyph_id),
        account.import_state
    )
}

/// `account pending`.
pub(crate) fn pending(out: &mut dyn Write, logins: &[PendingLogin]) -> io::Result<()> {
    if logins.is_empty() {
        return writeln!(out, "no refused logins and no sign-ups waiting");
    }
    let mut table = Table::new([
        "TOKEN",
        "GLYPH ID",
        "NAME",
        "FIRST SEEN",
        "LAST SEEN",
        "ATTEMPTS",
    ])
    .right_aligned(&[5]);
    for login in logins {
        table.row([
            login.token.clone(),
            login.masked_glyph_id.clone(),
            or_dash(login.display_name.as_deref()),
            login.first_seen.to_string(),
            login.last_seen.to_string(),
            login.attempts.to_string(),
        ]);
    }
    table.write(out)
}

/// `account reset-profile`.
pub(crate) fn profile_reset(out: &mut dyn Write, report: &ProfileResetReport) -> io::Result<()> {
    let removed: Vec<String> = report
        .removed
        .iter()
        .map(|(table, rows)| format!("{} {rows}", clean(table)))
        .collect();
    writeln!(
        out,
        "reset the profile of account {}: removed {}; snapshot {} keeps the old one",
        clean(&report.account.to_string()),
        if removed.is_empty() {
            "nothing".to_owned()
        } else {
            removed.join(", ")
        },
        report.snapshot
    )
}

/// `cornerstone import`.
pub(crate) fn cornerstone_imported(
    out: &mut dyn Write,
    report: &CornerstoneImported,
) -> io::Result<()> {
    writeln!(
        out,
        "account {} slot {}: revision {}, {} cells ({} of a stand-in kind, colours off by {} at \
         most), {} objects ({} items from the install); the slot's next claim raises it",
        clean(&report.account.to_string()),
        report.slot,
        report.revision,
        report.cells,
        report.stand_ins,
        report.farthest_colour,
        report.fixtures,
        report.items_found
    )
}

/// `import status`, `import arm`, `import cancel`, `import skip`.
pub(crate) fn import_status(out: &mut dyn Write, status: &ImportStatus) -> io::Result<()> {
    writeln!(
        out,
        "account {}: import {}",
        clean(&status.account.to_string()),
        status.state
    )?;
    if let Some(at) = status.imported_at {
        writeln!(
            out,
            "last imported {at} from build {}",
            clean(&or_dash(status.imported_from_build.as_deref()))
        )?;
    }
    if status.staged_rows.is_empty() {
        return writeln!(out, "staged rows: none");
    }
    let staged: Vec<String> = status
        .staged_rows
        .iter()
        .map(|(table, rows)| format!("{} {rows}", clean(table)))
        .collect();
    writeln!(out, "staged rows: {}", staged.join(", "))
}

/// `import apply`, for both the dry run and the real run.
pub(crate) fn apply_report(out: &mut dyn Write, report: &ApplyReport) -> io::Result<()> {
    writeln!(
        out,
        "{} for account {} (mode {}, cornerstones {})",
        if report.dry_run {
            "Dry run of import apply"
        } else {
            "Applied import"
        },
        clean(&report.account.to_string()),
        report.mode,
        if report.include_cornerstone {
            "included"
        } else {
            "excluded"
        }
    )?;
    if report.tables.is_empty() {
        writeln!(out, "no staged rows")?;
    } else {
        let mut table = Table::new(["TABLE", "ADDED", "REPLACED", "KEPT LOCAL", "UNCHANGED"])
            .right_aligned(&[1, 2, 3, 4]);
        for changes in &report.tables {
            table.row([
                changes.table.clone(),
                changes.added.to_string(),
                changes.replaced.to_string(),
                changes.kept_local.to_string(),
                changes.unchanged.to_string(),
            ]);
        }
        table.write(out)?;
    }
    match (report.cornerstone_revision, report.dry_run) {
        (Some(revision), true) => writeln!(out, "cornerstone: would write revision {revision}"),
        (Some(revision), false) => writeln!(out, "cornerstone: wrote revision {revision}"),
        (None, _) => writeln!(out, "cornerstone: unchanged"),
    }
}

/// `world list`.
pub(crate) fn worlds(out: &mut dyn Write, worlds: &[WorldSummary]) -> io::Result<()> {
    if worlds.is_empty() {
        return writeln!(out, "no worlds");
    }
    let mut table = Table::new([
        "ID",
        "NAME",
        "KIND",
        "TIER",
        "SEED",
        "AREAS",
        "PLAYERS",
        "PVP",
        "PROTECTION",
    ])
    .right_aligned(&[3, 4, 5, 6]);
    for world in worlds {
        table.row([
            world.id.to_string(),
            world.name.clone(),
            world.kind.to_string(),
            or_dash(world.tier),
            world.seed.to_string(),
            world.areas.to_string(),
            world.players.to_string(),
            on_off(world.pvp).to_owned(),
            on_off(world.protection).to_owned(),
        ]);
    }
    table.write(out)
}

/// `club list`.
pub(crate) fn clubs(out: &mut dyn Write, clubs: &[ClubSummary]) -> io::Result<()> {
    if clubs.is_empty() {
        return writeln!(out, "no clubs");
    }
    let mut table =
        Table::new(["ID", "NAME", "KIND", "MEMBERS", "INVITES", "WORLD"]).right_aligned(&[3, 4, 5]);
    for club in clubs {
        table.row([
            club.id.to_string(),
            club.name.clone(),
            if club.vault { "vault" } else { "world" }.to_owned(),
            club.members.to_string(),
            club.invites.to_string(),
            club.world.to_string(),
        ]);
    }
    table.write(out)
}

/// `club show`.
pub(crate) fn club(out: &mut dyn Write, report: &ClubReport) -> io::Result<()> {
    clubs(out, std::slice::from_ref(&report.club))?;
    let mut members = Table::new(["ACCOUNT", "RANK"]).right_aligned(&[1]);
    for member in &report.members {
        members.row([member.account.to_string(), member.rank.to_string()]);
    }
    members.write(out)?;
    let mut ranks = Table::new(["RANK", "NAME", "CHANGED", "PERMISSIONS"]);
    for rank in &report.ranks {
        let permissions = rank.permissions.iter().map(u8::to_string);
        ranks.row([
            rank.rank.to_string(),
            or_dash(rank.name.as_deref()),
            yes_no(rank.changed).to_owned(),
            permissions.collect::<Vec<_>>().join(","),
        ]);
    }
    ranks.write(out)
}

/// `auth status`, `auth signup`.
pub(crate) fn auth_status(
    out: &mut dyn Write,
    status: &libretrv_admin::results::AuthStatus,
) -> io::Result<()> {
    let switched = if status.switched.is_empty() {
        String::new()
    } else {
        format!(" ({} switched by an admin)", status.switched.join(", "))
    };
    writeln!(
        out,
        "auth {}: sign-up {}, approval {}{switched}; key exchange {}\n{} login(s), {} waiting \
         for approval, {} live ticket(s)",
        status.mode,
        status.signup,
        if status.approval { "on" } else { "off" },
        status.key_exchange,
        status.logins,
        status.awaiting,
        status.live_tickets
    )
}

/// `invite create`, `redeem create`, `account setup-code`, `account password-reset`.
pub(crate) fn code_issued(
    out: &mut dyn Write,
    code: &libretrv_admin::results::CodeIssued,
) -> io::Result<()> {
    let end = code
        .expires_at
        .map_or_else(|| "no end".to_owned(), |end| format!("until {end}"));
    let (what, how) = match (code.account, code.kind.as_str()) {
        (Some(account), _) => (
            format!("setup code {} for account {account}", code.id),
            "The player types a login name (its own, or a new one) and a new password in the \
             game's login window, then this code in the box that opens.",
        ),
        (None, "redeem") => (
            format!("redeem code {}, {} player(s)", code.id, code.uses),
            "A player types /redeem and this code in the game's chat; its claim waits in the \
             Claims window, once a player.",
        ),
        (None, _) => (
            format!("invite {}, {} use(s)", code.id, code.uses),
            "A new player types a new login name and password in the game's login window, then \
             this code in the box that opens.",
        ),
    };
    writeln!(
        out,
        "{what}, {end}:\n  {}\n(shown this once)\n{how}",
        clean(&code.code)
    )
}

/// `invite list`, `invite revoke`.
pub(crate) fn codes(
    out: &mut dyn Write,
    codes: &[libretrv_admin::results::CodeInfo],
) -> io::Result<()> {
    if codes.is_empty() {
        return writeln!(out, "no codes");
    }
    let mut table = Table::new([
        "ID", "KIND", "ACCOUNT", "LEFT", "USED", "ENDS", "STATE", "NOTE",
    ])
    .right_aligned(&[0, 3, 4]);
    for code in codes {
        let state = match (code.live, code.revoked_at) {
            (true, _) => "live",
            (false, Some(_)) => "revoked",
            (false, None) => "spent or ended",
        };
        let account = match (code.account, code.inviter) {
            (Some(account), _) => account.to_string(),
            (None, Some(inviter)) => format!("by {inviter}"),
            (None, None) => "-".to_owned(),
        };
        table.row([
            code.id.to_string(),
            code.kind.clone(),
            account,
            code.uses_left.to_string(),
            code.uses.to_string(),
            code.expires_at
                .map_or_else(|| "never".to_owned(), |end| end.to_string()),
            state.to_owned(),
            or_dash(code.note.as_deref()),
        ]);
    }
    table.write(out)
}

/// `auth sessions`.
pub(crate) fn tickets(
    out: &mut dyn Write,
    tickets: &[libretrv_admin::results::TicketInfo],
) -> io::Result<()> {
    if tickets.is_empty() {
        return writeln!(out, "no live tickets");
    }
    let mut table = Table::new([
        "ID",
        "ACCOUNT",
        "ADDRESS",
        "ISSUED",
        "EXPIRES",
        "FIRST USED",
    ]);
    for ticket in tickets {
        table.row([
            ticket.id.clone(),
            ticket.account.to_string(),
            or_dash(ticket.address.as_deref()),
            ticket.issued_at.to_string(),
            ticket.expires_at.to_string(),
            ticket
                .first_used_at
                .map_or_else(|| "-".to_owned(), |at| at.to_string()),
        ]);
    }
    table.write(out)
}

/// `auth revoke`.
pub(crate) fn tickets_revoked(
    out: &mut dyn Write,
    revoked: &libretrv_admin::results::RevokedTickets,
) -> io::Result<()> {
    writeln!(
        out,
        "account {}: {} ticket(s) revoked, {} session(s) ended; it logs in again with its password",
        revoked.account, revoked.tickets, revoked.sessions
    )
}

/// `club disband`.
pub(crate) fn club_disbanded(out: &mut dyn Write, club: &ClubSummary) -> io::Result<()> {
    writeln!(
        out,
        "disbanded club {} {} ({} members, {} invites told; its world {} kept)",
        club.id,
        clean(&club.name),
        club.members,
        club.invites,
        club.world
    )
}

/// `gear restat`: each stat of each piece, its amount before and after.
pub(crate) fn gear_restat(out: &mut dyn Write, report: &GearRestatReport) -> io::Result<()> {
    let verb = if report.applied {
        "raised"
    } else {
        "would raise (dry run; --apply writes)"
    };
    writeln!(out, "{verb} {} pieces", report.pieces.len())?;
    if report.pieces.is_empty() {
        return Ok(());
    }
    let mut table = Table::new([
        "HOLDER",
        "CONTAINER",
        "SLOT",
        "PREFAB",
        "RARITY",
        "STAT",
        "OP",
        "BEFORE",
        "AFTER",
    ])
    .right_aligned(&[1, 2, 4, 5, 6, 7, 8]);
    for piece in &report.pieces {
        for stat in &piece.stats {
            table.row([
                piece.holder.clone(),
                piece
                    .container
                    .map_or_else(|| "-".to_owned(), |c| c.to_string()),
                piece.slot.to_string(),
                clean(&piece.prefab),
                piece.rarity.to_string(),
                stat.stat.to_string(),
                stat.op.to_string(),
                format!("{:.1}", stat.before),
                format!("{:.1}", stat.after),
            ]);
        }
    }
    table.write(out)
}

/// `club detached`.
pub(crate) fn detached_clubs(out: &mut dyn Write, clubs: &[DetachedClub]) -> io::Result<()> {
    if clubs.is_empty() {
        return writeln!(out, "no detached clubs");
    }
    let mut table = Table::new([
        "ID",
        "NAME",
        "KIND",
        "WORLD",
        "DISBANDED",
        "CHEST SLOTS",
        "PLACED SLOTS",
    ])
    .right_aligned(&[5, 6]);
    for club in clubs {
        table.row([
            club.id.to_string(),
            club.name.clone(),
            if club.vault { "vault" } else { "world" }.to_owned(),
            club.world.to_string(),
            club.disbanded_at.to_string(),
            club.chest_slots.to_string(),
            club.placed_slots.to_string(),
        ]);
    }
    table.write(out)
}

/// `club restore`.
pub(crate) fn club_restored(out: &mut dyn Write, club: &ClubSummary) -> io::Result<()> {
    writeln!(
        out,
        "restored club {} {} (its world {}; its Master told)",
        club.id,
        clean(&club.name),
        club.world
    )
}

/// `club purge`.
pub(crate) fn club_purged(out: &mut dyn Write, purged: &PurgedClub) -> io::Result<()> {
    writeln!(
        out,
        "purged club {} and its world {} ({} block edits, {} objects)",
        purged.id, purged.world, purged.edits, purged.objects
    )
}

/// `world create`.
pub(crate) fn world_created(out: &mut dyn Write, world: &WorldSummary) -> io::Result<()> {
    match world.tier {
        Some(tier) => writeln!(
            out,
            "created world {} {} ({} of tier {tier}, seed {})",
            world.id,
            clean(&world.name),
            world.kind,
            world.seed
        ),
        None => writeln!(
            out,
            "created world {} {} ({}, seed {})",
            world.id,
            clean(&world.name),
            world.kind,
            world.seed
        ),
    }
}

/// `world tp`.
pub(crate) fn world_travel(out: &mut dyn Write, travel: &WorldTravel) -> io::Result<()> {
    let at = travel.position.map_or_else(
        || "its spawn".to_owned(),
        |[x, y, z]| format!("{x}, {y}, {z}"),
    );
    if travel.changed {
        writeln!(
            out,
            "account {} goes to world {} {} at {at}; its client loads the world",
            travel.account,
            travel.world.id,
            clean(&travel.world.name)
        )
    } else {
        writeln!(
            out,
            "account {} teleported in world {} {} to {at}",
            travel.account,
            travel.world.id,
            clean(&travel.world.name)
        )
    }
}

/// A dungeon's line: its kit, kind, biome, origin, span and start.
fn dungeon_line(dungeon: &DungeonSummary) -> String {
    let [x0, z0, x1, z1] = dungeon.span;
    let [ox, oy, oz] = dungeon.origin;
    let [sx, sy, sz] = dungeon.start;
    format!(
        "{} ({}, {}) at {ox}, {oy}, {oz}, x {x0} to {x1}, z {z0} to {z1}; start {sx}, {sy}, {sz}{}{}",
        clean(&dungeon.kit),
        dungeon.kind,
        clean(&dungeon.biome),
        dungeon
            .boss
            .map_or_else(String::new, |[x, y, z]| format!("; boss {x}, {y}, {z}")),
        if dungeon.placed_by_admin {
            " (placed by an admin)"
        } else {
            ""
        }
    )
}

/// `world zone`.
pub(crate) fn zone(out: &mut dyn Write, report: &ZoneReport) -> io::Result<()> {
    let [x, z] = report.at;
    let zone = match (report.zone, &report.biome) {
        (Some(zone), Some(biome)) => format!("zone {zone}, {}", clean(biome)),
        _ => "no zone".to_owned(),
    };
    writeln!(
        out,
        "world {} {} at {x}, {z}: {zone}, level {}{}",
        report.world.id,
        clean(&report.world.name),
        report.level,
        report
            .height
            .map_or_else(String::new, |height| format!(", ground at {height}"))
    )?;
    if let Some(dungeon) = &report.dungeon {
        writeln!(out, "dungeon: {}", dungeon_line(dungeon))?;
    }
    Ok(())
}

/// `world dungeon list`.
pub(crate) fn dungeons(out: &mut dyn Write, list: &DungeonList) -> io::Result<()> {
    writeln!(
        out,
        "world {} {}: {} dungeons",
        list.world.id,
        clean(&list.world.name),
        list.dungeons.len()
    )?;
    for dungeon in &list.dungeons {
        writeln!(out, "  {}", dungeon_line(dungeon))?;
    }
    Ok(())
}

/// `world dungeon place`.
pub(crate) fn dungeon_placed(out: &mut dyn Write, placed: &DungeonPlaced) -> io::Result<()> {
    writeln!(
        out,
        "placed in world {} {}: {}; {} players got its columns",
        placed.world.id,
        clean(&placed.world.name),
        dungeon_line(&placed.dungeon),
        placed.players
    )
}

/// `subclass set`.
pub(crate) fn subclass(
    out: &mut dyn Write,
    report: &libretrv_admin::results::SubclassReport,
) -> io::Result<()> {
    writeln!(
        out,
        "account {}, class {}: subclass {}; {}",
        clean(&report.account.to_string()),
        clean(&report.class),
        clean(report.subclass.as_deref().unwrap_or("none")),
        when_seen(report.online)
    )
}

/// `progression show` and `progression set`.
pub(crate) fn progression(
    out: &mut dyn Write,
    report: &libretrv_admin::results::ProgressionReport,
) -> io::Result<()> {
    let seen = when_seen(report.online);
    let account = clean(&report.account.to_string());
    if report.systems.is_empty() {
        return writeln!(out, "account {account}: no progression status; {seen}");
    }
    writeln!(out, "account {account}: {seen}")?;
    for system in &report.systems {
        let list = |ids: &[String]| clean(&ids.join(" "));
        writeln!(
            out,
            "  {}: {} upgrades held: {}",
            clean(&system.system),
            system.upgrades.len(),
            list(&system.upgrades)
        )?;
        writeln!(
            out,
            "    {} unlocked: {}; {} claims paid",
            system.unlocked.len(),
            list(&system.unlocked),
            system.claims_paid
        )?;
    }
    Ok(())
}

/// `account privilege`.
pub(crate) fn privilege(
    out: &mut dyn Write,
    report: &libretrv_admin::results::PrivilegeReport,
) -> io::Result<()> {
    writeln!(
        out,
        "account {}: privilege {} ({}); {}",
        clean(&report.account.to_string()),
        report.privilege,
        match report.privilege {
            1000.. => "developer",
            400.. => "staff",
            _ => "player",
        },
        if report.online {
            "its player has it now"
        } else {
            "at its next login"
        }
    )
}

/// A player's power rank and Light in a world, `, power rank 1966, Light 610`; nothing for one in
/// no world.
fn standing(power_rank: Option<i64>, light: Option<i64>) -> String {
    let rank = power_rank.map_or_else(String::new, |rank| format!(", power rank {rank}"));
    let light = light.map_or_else(String::new, |light| format!(", Light {light}"));
    rank + &light
}

/// `account collections`.
pub(crate) fn collections_mode(
    out: &mut dyn Write,
    report: &libretrv_admin::results::CollectionsModeReport,
) -> io::Result<()> {
    let standing = standing(report.power_rank, report.light);
    writeln!(
        out,
        "account {}: collections {}{standing}; {}",
        clean(&report.account.to_string()),
        report.mode.as_str(),
        if report.online {
            "its player sees it now"
        } else {
            "at its next login"
        }
    )
}

/// `world place`.
pub(crate) fn object_placed(out: &mut dyn Write, placed: &ObjectPlaced) -> io::Result<()> {
    let [x, y, z] = placed.at;
    writeln!(
        out,
        "placed {} in world {} {} at {x}, {y}, {z}, turned {} (object {})",
        clean(&placed.object),
        placed.world.id,
        clean(&placed.world.name),
        u32::from(placed.rotation) * 90,
        placed.id
    )
}

/// `world regen`.
pub(crate) fn world_regen(out: &mut dyn Write, report: &WorldRegenReport) -> io::Result<()> {
    writeln!(
        out,
        "world {} {} made anew: seed {} (was {}), {} block edits discarded, {} players load it again",
        report.world.id,
        clean(&report.world.name),
        report.world.seed,
        report.old_seed,
        report.edits_discarded,
        report.players
    )
}

/// `world assign`.
pub(crate) fn world_assigned(out: &mut dyn Write, assignment: &WorldAssignment) -> io::Result<()> {
    match &assignment.world {
        Some(world) => writeln!(
            out,
            "account {}'s next logins go to world {} {}",
            assignment.account,
            world.id,
            clean(&world.name)
        ),
        None => writeln!(
            out,
            "account {}'s next logins go to the hub",
            assignment.account
        ),
    }
}

/// `world reset`.
pub(crate) fn world_reset(out: &mut dyn Write, report: &WorldResetReport) -> io::Result<()> {
    writeln!(
        out,
        "reset world {} {}: {} block edits and {} placed objects discarded",
        report.world.id,
        clean(&report.world.name),
        report.chunk_edits_removed,
        report.objects_removed
    )
}

/// `world pvp`.
pub(crate) fn world_pvp(out: &mut dyn Write, report: &WorldPvpReport) -> io::Result<()> {
    writeln!(
        out,
        "PvP {} in world {} {}{}",
        on_off(report.world.pvp),
        report.world.id,
        clean(&report.world.name),
        if report.changed { "" } else { " (unchanged)" }
    )
}

/// `world protection`.
pub(crate) fn world_protection(
    out: &mut dyn Write,
    report: &WorldProtectionReport,
) -> io::Result<()> {
    writeln!(
        out,
        "protection {} in world {} {}: {}{}",
        on_off(report.world.protection),
        report.world.id,
        clean(&report.world.name),
        if report.world.protection {
            "the official protection holds"
        } else {
            "every block can be mined"
        },
        if report.changed { "" } else { " (unchanged)" }
    )
}

/// `world protect`.
pub(crate) fn area_added(out: &mut dyn Write, area: &ProtectedArea) -> io::Result<()> {
    writeln!(
        out,
        "protected area {} in world {}: {}{}",
        area.id,
        area.world_id,
        area.aabb,
        area.label
            .as_deref()
            .map(|label| format!(" ({})", clean(label)))
            .unwrap_or_default()
    )
}

/// `world unprotect`.
pub(crate) fn area_removed(out: &mut dyn Write, area: &ProtectedArea) -> io::Result<()> {
    writeln!(
        out,
        "removed protected area {} from world {} ({})",
        area.id, area.world_id, area.aabb
    )
}

/// `world areas`.
pub(crate) fn areas(out: &mut dyn Write, areas: &[ProtectedArea]) -> io::Result<()> {
    if areas.is_empty() {
        return writeln!(out, "no protected areas");
    }
    let mut table = Table::new(["ID", "MIN", "MAX", "LABEL", "CREATED"]);
    for area in areas {
        let [x0, y0, z0] = area.aabb.min();
        let [x1, y1, z1] = area.aabb.max();
        table.row([
            area.id.to_string(),
            format!("{x0},{y0},{z0}"),
            format!("{x1},{y1},{z1}"),
            or_dash(area.label.as_deref()),
            area.created_at.to_string(),
        ]);
    }
    table.write(out)
}

/// A point to one decimal: `10.5, 64.0, -3.2`.
fn point([x, y, z]: [f32; 3]) -> String {
    format!("{x:.1}, {y:.1}, {z:.1}")
}

fn percent(value: Option<f32>) -> String {
    value.map_or_else(|| "-".to_owned(), |value| format!("{value:.1}%"))
}

/// `bench set`, `bench show`, `bench stop`: the test and how its world bore it lately.
pub(crate) fn bench(out: &mut dyn Write, bench: &BenchStatus) -> io::Result<()> {
    let Some(world) = &bench.world_name else {
        return writeln!(out, "no load test runs");
    };
    let world = clean(world);
    if bench.wanted == 0 {
        writeln!(out, "the load test in {world} is over")?;
    } else {
        writeln!(
            out,
            "load test in {world}: {} of {} players in, {}{}; {} left",
            bench.players,
            bench.wanted,
            bench.activity,
            if bench.hidden { ", hidden" } else { "" },
            duration(bench.seconds_left)
        )?;
    }
    if let Some(trouble) = &bench.trouble {
        writeln!(out, "no more can enter: {}", clean(trouble))?;
    }
    if bench.window.is_none() {
        if bench.wanted > 0 {
            writeln!(out, "nothing measured yet: the players settle in first")?;
        }
        return Ok(());
    }
    bench_header(out)?;
    bench_row(out, bench)
}

/// The columns of [`bench_row`]: their titles and widths. A `bench run` prints each row as its step
/// ends, so the widths are fixed.
const BENCH_COLUMNS: [(&str, usize); 11] = [
    ("PLAYERS", 7),
    ("VERDICT", 10),
    ("TRVD CPU", 8),
    ("WORLD", 6),
    ("THINK P99", 9),
    ("LATE", 6),
    ("MOVES P50/P99", 13),
    ("SENT", 9),
    ("CHUNKS/S", 8),
    ("MOBS", 9),
    ("MEMORY", 7),
];

pub(crate) fn bench_header(out: &mut dyn Write) -> io::Result<()> {
    bench_cells(out, &BENCH_COLUMNS.map(|(title, _)| title.to_owned()))
}

/// One head count and how the world bore it: trvd's processor time in percent of a core, the
/// world's own thread, its thinks, the time a move takes to another player.
pub(crate) fn bench_row(out: &mut dyn Write, bench: &BenchStatus) -> io::Result<()> {
    let players = bench.players.to_string();
    let Some(window) = &bench.window else {
        return writeln!(out, "{players:>7}  nothing measured yet");
    };
    let ms = |ms: Option<f64>| ms.map_or("-".to_owned(), |ms| format!("{ms:.0}"));
    bench_cells(
        out,
        &[
            players,
            window.verdict.to_string(),
            format!("{:.0} %", window.cpu_percent),
            format!("{:.0} %", window.world_thread_percent),
            format!("{:.1} ms", window.think_p99_ms),
            format!("{:.1} %", window.late_percent),
            format!("{}/{} ms", ms(window.relay_p50_ms), ms(window.relay_p99_ms)),
            format!("{:.0} kB/s", window.sent_kb_s),
            format!("{:.0}", window.columns_s),
            format!("{}/{}", window.mobs_awake, window.mobs),
            format!("{} MB", window.memory_mb),
        ],
    )?;
    if window.dropped > 0 {
        writeln!(
            out,
            "         {} moves, messages or connections lost",
            window.dropped
        )?;
    }
    Ok(())
}

fn bench_cells(out: &mut dyn Write, cells: &[String; 11]) -> io::Result<()> {
    let line: Vec<String> = (cells.iter().zip(BENCH_COLUMNS))
        .map(|(cell, (_, width))| format!("{cell:>width$}"))
        .collect();
    writeln!(out, "{}", line.join("  "))
}

/// The nearest entities a puppet's report lists: an adventure world shows it some thousand.
const NEAREST_SEEN: usize = 40;

/// `puppet add`, `puppet status`, `puppet act`: the puppet, the nearest entities it sees and the
/// messages it received most often.
pub(crate) fn puppet(out: &mut dyn Write, puppet: &PuppetStatus) -> io::Result<()> {
    writeln!(
        out,
        "puppet {}: account {}, entity {}, world {}, {}",
        puppet.id,
        puppet.account,
        puppet.entity,
        puppet.world,
        if puppet.visible { "visible" } else { "hidden" }
    )?;
    writeln!(
        out,
        "mode {}, position {}, yaw {:.1}, health {}",
        clean(&puppet.mode),
        point(puppet.position),
        puppet.yaw_degrees,
        percent(puppet.health_percent)
    )?;
    writeln!(
        out,
        "hits dealt {}, damage {}, kills {}, hits taken {}",
        puppet.hits_dealt, puppet.damage_dealt, puppet.kills, puppet.hits_taken
    )?;
    if let Some(note) = &puppet.note {
        writeln!(out, "note: {}", clean(note))?;
    }

    writeln!(out)?;
    if puppet.mobs.is_empty() {
        writeln!(out, "nothing seen")?;
    } else {
        let mut table = Table::new(["ENTITY", "ASSET PATH", "DISTANCE", "HEALTH", "DYING"])
            .right_aligned(&[0, 2, 3]);
        for mob in puppet.mobs.iter().take(NEAREST_SEEN) {
            table.row([
                mob.entity.to_string(),
                or_dash(mob.asset_path.as_deref()),
                format!("{:.1}", mob.distance),
                or_dash(mob.health),
                yes_no(mob.dying).to_owned(),
            ]);
        }
        table.write(out)?;
        let more = puppet.mobs.len().saturating_sub(NEAREST_SEEN);
        if more > 0 {
            writeln!(out, "and {more} more farther off")?;
        }
    }

    writeln!(out)?;
    if puppet.received.is_empty() {
        return writeln!(out, "no messages received");
    }
    let mut received: Vec<&MessageCount> = puppet.received.iter().collect();
    received.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
    let mut table = Table::new(["RECEIVED", "COUNT"]).right_aligned(&[1]);
    for message in received.iter().take(TOP_RECEIVED) {
        table.row([message.name.clone(), message.count.to_string()]);
    }
    table.write(out)?;
    let more = received.len().saturating_sub(TOP_RECEIVED);
    if more > 0 {
        writeln!(out, "and {more} more message names")?;
    }
    Ok(())
}

/// `puppet remove`: the puppet as it was last.
pub(crate) fn puppet_removed(out: &mut dyn Write, removed: &PuppetStatus) -> io::Result<()> {
    writeln!(out, "removed puppet {}, as it was last:", removed.id)?;
    puppet(out, removed)
}

/// `puppet list`.
pub(crate) fn puppets(out: &mut dyn Write, puppets: &[PuppetStatus]) -> io::Result<()> {
    if puppets.is_empty() {
        return writeln!(out, "no puppets");
    }
    let mut table = Table::new([
        "ID", "ACCOUNT", "ENTITY", "WORLD", "VISIBLE", "MODE", "POSITION", "HEALTH", "KILLS",
        "SEES",
    ])
    .right_aligned(&[0, 2, 7, 8, 9]);
    for puppet in puppets {
        let [x, y, z] = puppet.position;
        table.row([
            puppet.id.to_string(),
            puppet.account.to_string(),
            puppet.entity.to_string(),
            puppet.world.to_string(),
            yes_no(puppet.visible).to_owned(),
            puppet.mode.clone(),
            format!("{x:.1},{y:.1},{z:.1}"),
            percent(puppet.health_percent),
            puppet.kills.to_string(),
            puppet.mobs.len().to_string(),
        ]);
    }
    table.write(out)
}

/// `trade list`: one row per side of each trade, the one who started it first, and one per post
/// in use without a trade.
pub(crate) fn trades(out: &mut dyn Write, posts: &[TradePostReport]) -> io::Result<()> {
    if posts.is_empty() {
        return writeln!(out, "no trading post in use");
    }
    let mut table = Table::new([
        "WORLD", "POST", "WAITING", "TRADE", "ACCOUNT", "STATE", "OFFERED", "IDLE",
    ])
    .right_aligned(&[1, 2, 3, 6]);
    for post in posts {
        let place = [
            post.world_name.clone(),
            post.post.to_string(),
            post.pending.to_string(),
        ];
        if post.trades.is_empty() {
            let [world, entity, waiting] = place.clone();
            let dash = || "-".to_owned();
            table.row([
                world,
                entity,
                waiting,
                dash(),
                dash(),
                dash(),
                dash(),
                dash(),
            ]);
        }
        for trade in &post.trades {
            for side in &trade.sides {
                let [world, entity, waiting] = place.clone();
                table.row([
                    world,
                    entity,
                    waiting,
                    trade.key.to_string(),
                    side.account.to_string(),
                    side.state.clone(),
                    side.offered.to_string(),
                    duration(trade.idle_s),
                ]);
            }
        }
    }
    table.write(out)
}

fn listing_state(state: ListingStateName) -> &'static str {
    match state {
        ListingStateName::Open => "open",
        ListingStateName::Expired => "expired",
        ListingStateName::Sold => "sold",
        ListingStateName::Revoked => "revoked",
    }
}

/// `market list`.
pub(crate) fn listings(out: &mut dyn Write, listings: &[ListingReport]) -> io::Result<()> {
    if listings.is_empty() {
        return writeln!(out, "no listings");
    }
    let mut table = Table::new([
        "ID", "SELLER", "SLOT", "COUNT", "ITEM", "PRICE", "STATE", "LISTED", "ENDS",
    ])
    .right_aligned(&[1, 2, 3, 5]);
    for listing in listings {
        table.row([
            listing.id.clone(),
            listing.seller.to_string(),
            listing.slot.to_string(),
            listing.count.to_string(),
            listing.prefab.clone(),
            listing.price.to_string(),
            listing_state(listing.state).to_owned(),
            listing.listed.to_string(),
            listing.ends.to_string(),
        ]);
    }
    table.write(out)
}

/// `market cancel`.
pub(crate) fn listing_cancelled(out: &mut dyn Write, done: &ListingCancelled) -> io::Result<()> {
    let listing = &done.listing;
    writeln!(
        out,
        "listing {} of seller {} revoked: {} x{} at {} flux; the seller claims it back from slot {} \
         with its fee{}",
        clean(&listing.id),
        listing.seller,
        clean(&listing.prefab),
        listing.count,
        listing.price,
        listing.slot,
        if done.told {
            " (shown at once)"
        } else {
            " (shown at its next entry)"
        },
    )
}

/// `audit tail`.
pub(crate) fn audit(out: &mut dyn Write, entries: &[AuditEntry]) -> io::Result<()> {
    if entries.is_empty() {
        return writeln!(out, "no audit entries");
    }
    let mut table = Table::new(["ID", "TIME", "UID", "PID", "ACTION", "TARGET", "NOTE"])
        .right_aligned(&[0, 2, 3]);
    for entry in entries {
        table.row([
            entry.id.to_string(),
            entry.ts.to_string(),
            entry.actor_uid.to_string(),
            or_dash(entry.actor_pid),
            entry.action.clone(),
            or_dash(entry.target.as_deref()),
            or_dash(entry.note.as_deref()),
        ]);
    }
    table.write(out)
}

/// The slots of an item report, as a table.
fn slots(out: &mut dyn Write, slots: &[HeldItem]) -> io::Result<()> {
    let mut table = Table::new(["CONTAINER", "SLOT", "COUNT", "ITEM"]).right_aligned(&[1, 2]);
    for slot in slots {
        table.row([
            slot.container.to_string(),
            slot.slot.to_string(),
            slot.count.to_string(),
            slot.prefab.as_deref().unwrap_or("(empty)").to_owned(),
        ]);
    }
    table.write(out)
}

/// `item grant`, `item remove`, `gear grant`, `gem grant`: the piece or gem made, then the slots.
pub(crate) fn items_changed(out: &mut dyn Write, report: &InventoryReport) -> io::Result<()> {
    if let Some(made) = &report.made {
        made_item(out, made)?;
    }
    writeln!(
        out,
        "changed {} slot(s) of account {}; {}",
        report.slots.len(),
        clean(&report.account.to_string()),
        when_seen(report.online)
    )?;
    slots(out, &report.slots)
}

/// `wallet grant`: what was given or taken back, never a balance.
pub(crate) fn wallet(
    out: &mut dyn Write,
    report: &libretrv_admin::results::WalletReport,
) -> io::Result<()> {
    let given = if report.amount < 0 {
        "taken back"
    } else {
        "given"
    };
    let seen = when_seen(report.online);
    let account = clean(&report.account.to_string());
    let currency = match report.currency {
        libretrv_admin::CurrencyName::Credits => "credits",
        libretrv_admin::CurrencyName::Cubits => "cubits",
    };
    let amount = report.amount.unsigned_abs();
    writeln!(
        out,
        "account {account}: {amount} {currency} {given}; {seen}"
    )
}

/// `store grant`: the product or named list given, never a balance.
pub(crate) fn store_grant(
    out: &mut dyn Write,
    report: &libretrv_admin::results::StoreGrantReport,
) -> io::Result<()> {
    let seen = when_seen(report.online);
    let given = report.product.as_deref().or(report.entitlement.as_deref());
    let account = clean(&report.account.to_string());
    let given = clean(given.unwrap_or_default());
    writeln!(out, "account {account}: {given} given; {seen}")
}

/// `xp grant`, `level set`: the class's level and experience before and after.
pub(crate) fn class_progress(out: &mut dyn Write, report: &ClassProgressReport) -> io::Result<()> {
    let shown = |progress: &ClassProgress| match (progress.needed, progress.paragon_needed) {
        (Some(needed), _) => format!("level {} ({} / {} xp)", progress.level, progress.xp, needed),
        (None, Some(paragon)) => format!(
            "level {} (the highest), Paragon {} ({} / {} xp)",
            progress.level, progress.paragon, progress.xp, paragon
        ),
        (None, None) => format!("level {} (the highest)", progress.level),
    };
    writeln!(
        out,
        "account {}, class {}{}: {} -> {}, {} xp gained; {}",
        clean(&report.account.to_string()),
        clean(&report.class),
        if report.active { " (active)" } else { "" },
        shown(&report.before),
        shown(&report.after),
        report.gained,
        when_seen(report.online)
    )
}

/// `collection grant`, `collection remove`: how many collectables changed, the power rank and
/// Light.
pub(crate) fn collections_changed(
    out: &mut dyn Write,
    report: &CollectionReport,
) -> io::Result<()> {
    let standing = standing(report.power_rank, report.light);
    writeln!(
        out,
        "account {}: {} collectable(s) changed{standing}; {}",
        clean(&report.account.to_string()),
        report.changed.len(),
        when_seen(report.online)
    )?;
    for key in &report.changed {
        writeln!(out, "  {}", clean(key))?;
    }
    Ok(())
}

/// `collection list`: the all-collections switch, then for each kind how many the player owns
/// out of the total, followed by the entries the player owns itself, with the game's defaults
/// marked `default` (for recipes, the ones it unlocked).
pub(crate) fn collections_held(
    out: &mut dyn Write,
    report: &CollectionListReport,
) -> io::Result<()> {
    let standing = standing(report.power_rank, report.light);
    writeln!(
        out,
        "account {}: collections {}{standing}{}",
        clean(&report.account.to_string()),
        report.mode.as_str(),
        if report.online { ", in a world" } else { "" }
    )?;
    for kind in &report.kinds {
        writeln!(
            out,
            "  {:<14} {} owned of {}",
            kind.kind.as_str(),
            kind.owned,
            kind.total
        )?;
        for held in &kind.earned {
            let from = if held.default { "default" } else { "earned" };
            writeln!(out, "    {from} {}", clean(&held.key))?;
        }
        for key in &kind.unlocked {
            writeln!(out, "    unlocked {}", clean(key))?;
        }
    }
    Ok(())
}

/// `mastery grant`, `mastery set`: the mastery level and experience before and after, and its
/// power rank.
pub(crate) fn mastery(out: &mut dyn Write, report: &MasteryReport) -> io::Result<()> {
    let shown = |progress: &MasteryProgress| match progress.needed {
        Some(needed) => format!("level {} ({} / {} xp)", progress.level, progress.xp, needed),
        None => format!("level {} (the highest)", progress.level),
    };
    writeln!(
        out,
        "account {}, TRV mastery: {} -> {}, {} xp gained, power rank {}; {}",
        clean(&report.account.to_string()),
        shown(&report.before),
        shown(&report.after),
        report.gained,
        report.power_rank,
        when_seen(report.online)
    )
}

/// Prints a piece or gem made by a grant: its name and values, then its stats, each marked as
/// given or rolled.
fn made_item(out: &mut dyn Write, made: &MadeItem) -> io::Result<()> {
    let mut values = Vec::new();
    if let Some(rarity) = &made.rarity {
        values.push(clean(rarity));
    }
    if let Some(tier) = made.tier {
        values.push(format!("tier {tier}"));
    }
    values.push(format!("level {}", made.level));
    if let Some(style) = &made.style {
        values.push(format!("style {}", clean(style)));
    }
    writeln!(
        out,
        "made {} ({}): {}",
        clean(made.name.as_deref().unwrap_or("unnamed")),
        clean(&made.prefab),
        values.join(", ")
    )?;
    let mut table = Table::new(["STAT", "AMOUNT", "GIVEN"]).right_aligned(&[1]);
    for stat in &made.stats {
        table.row([
            stat.stat.clone(),
            amount(stat.amount),
            match stat.given {
                Given::Amount => "amount",
                Given::Stat => "stat",
                Given::Rolled => "rolled",
            }
            .to_owned(),
        ]);
    }
    table.write(out)?;
    if !made.rolled.is_empty() {
        let rolled: Vec<String> = made.rolled.iter().map(|what| clean(what)).collect();
        writeln!(out, "rolled: {}", rolled.join(", "))?;
    }
    Ok(())
}

/// An amount, with at most three decimals and none that are 0.
fn amount(value: f32) -> String {
    let text = format!("{value:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// What `item find` found.
pub(crate) fn item_matches(out: &mut dyn Write, found: &ItemMatches) -> io::Result<()> {
    if found.matches.is_empty() {
        return writeln!(out, "no item matches");
    }
    let mut table = Table::new(["NAME", "RARITY", "TYPE", "PREFAB"]);
    for item in &found.matches {
        table.row(item_cells(item));
    }
    table.write(out)?;
    let shown = found.matches.len();
    if usize::try_from(found.total).unwrap_or(usize::MAX) > shown {
        writeln!(out, "{shown} of {} matches shown", found.total)?;
    }
    Ok(())
}

/// The numbered list of items to choose from; `more` when there were more than it lists.
pub(crate) fn item_choices(
    out: &mut dyn Write,
    candidates: &[ItemMatch],
    more: bool,
) -> io::Result<()> {
    let mut table = Table::new(["#", "NAME", "RARITY", "TYPE", "PREFAB"]).right_aligned(&[0]);
    for (index, item) in candidates.iter().enumerate() {
        let [name, rarity, kind, prefab] = item_cells(item);
        table.row([(index + 1).to_string(), name, rarity, kind, prefab]);
    }
    table.write(out)?;
    if more {
        writeln!(out, "(more match; more words narrow them)")?;
    }
    Ok(())
}

/// A found item's name, rarity, type (or else its category) and prefab.
fn item_cells(item: &ItemMatch) -> [String; 4] {
    let kind = if item.item_type.is_empty() {
        &item.category
    } else {
        &item.item_type
    };
    [
        or_dash(item.name.as_deref()),
        item.rarity_name.clone(),
        if kind.is_empty() { "-" } else { kind }.to_owned(),
        item.prefab.clone(),
    ]
}

/// `item list`.
pub(crate) fn items_held(out: &mut dyn Write, report: &InventoryReport) -> io::Result<()> {
    if report.slots.is_empty() {
        return writeln!(
            out,
            "account {} holds nothing",
            clean(&report.account.to_string())
        );
    }
    writeln!(
        out,
        "account {} holds {} stack(s){}",
        clean(&report.account.to_string()),
        report.slots.len(),
        if report.online { "; in a world" } else { "" }
    )?;
    slots(out, &report.slots)
}

/// A sanction's end, for tables: `for good`, or its time.
fn sanction_end(info: &libretrv_admin::results::SanctionInfo) -> String {
    match (&info.ends_at, info.kind) {
        (_, libretrv_admin::results::SanctionKindName::Kick) => "-".to_owned(),
        (Some(end), _) => end.to_string(),
        (None, _) => "for good".to_owned(),
    }
}

fn sanction_kind(info: &libretrv_admin::results::SanctionInfo) -> String {
    let kind = match info.kind {
        libretrv_admin::results::SanctionKindName::Ban => "ban",
        libretrv_admin::results::SanctionKindName::Mute => "mute",
        libretrv_admin::results::SanctionKindName::Kick => "kick",
        libretrv_admin::results::SanctionKindName::Trade => "trade block",
    };
    match info.channel {
        Some(channel) => format!("{kind} ({})", channel.as_str()),
        None => kind.to_owned(),
    }
}

/// `mod ban` and `mod mute`.
pub(crate) fn sanctioned(
    out: &mut dyn Write,
    made: &libretrv_admin::results::Sanctioned,
) -> io::Result<()> {
    let info = &made.sanction;
    let online = if made.online {
        "; the player was online"
    } else {
        ""
    };
    writeln!(
        out,
        "account {}: {} {} until {}{online}",
        info.account,
        sanction_kind(info),
        info.id,
        sanction_end(info)
    )
}

/// `mod unban` and `mod unmute`.
pub(crate) fn lifted(
    out: &mut dyn Write,
    lifted: &libretrv_admin::results::Lifted,
) -> io::Result<()> {
    writeln!(out, "account {}: {} lifted", lifted.account, lifted.lifted)
}

/// `mod history`.
pub(crate) fn sanctions(
    out: &mut dyn Write,
    history: &libretrv_admin::results::AccountSanctions,
) -> io::Result<()> {
    writeln!(
        out,
        "account {}: {} spam report(s) open, {} in all",
        history.account, history.reports_open, history.reports_all
    )?;
    if history.sanctions.is_empty() {
        return writeln!(out, "no bans, mutes or kicks");
    }
    let mut table =
        Table::new(["ID", "KIND", "MADE", "ENDS", "STATE", "REASON"]).right_aligned(&[0]);
    for info in &history.sanctions {
        let state = match (info.in_force, &info.lifted_at) {
            (true, _) => "in force".to_owned(),
            (false, Some(at)) => format!("lifted {at}"),
            (false, None) => "over".to_owned(),
        };
        table.row([
            info.id.to_string(),
            sanction_kind(info),
            info.created_at.to_string(),
            sanction_end(info),
            state,
            clean(&info.reason),
        ]);
    }
    table.write(out)
}

/// `whoami`.
pub(crate) fn role(
    out: &mut dyn Write,
    role: &libretrv_admin::results::RoleInfo,
) -> io::Result<()> {
    writeln!(out, "role: {}", role.role.as_str())?;
    writeln!(out, "methods: {}", clean(&role.methods.join(", ")))
}

/// `mod record`.
pub(crate) fn record(
    out: &mut dyn Write,
    record: &libretrv_admin::results::AccountRecord,
) -> io::Result<()> {
    let seen = (record.last_login.as_ref()).map_or_else(|| "never".to_owned(), ToString::to_string);
    let online = (record.online_in.as_deref())
        .map_or_else(String::new, |world| format!("; online in {}", clean(world)));
    writeln!(out, "account {}: last login {seen}{online}", record.account)?;
    sanctions(
        out,
        &libretrv_admin::results::AccountSanctions {
            account: record.account.clone(),
            sanctions: record.sanctions.clone(),
            reports_open: record.reports_open,
            reports_all: record.reports_all,
        },
    )?;
    if record.notes.is_empty() {
        writeln!(out, "no notes")?;
    } else {
        let mut table = Table::new(["NOTE", "WRITTEN", "BY", "TEXT"]).right_aligned(&[0]);
        for note in &record.notes {
            table.row([
                note.id.to_string(),
                note.created_at.to_string(),
                clean(&note.author),
                clean(&note.text),
            ]);
        }
        table.write(out)?;
    }
    if record.address_days == 0 {
        return writeln!(out, "no login addresses are kept (admin.address_days: 0)");
    }
    if record.alts.is_empty() {
        return writeln!(
            out,
            "no other account logged in from its addresses (last {} days)",
            record.address_days
        );
    }
    let mut table = Table::new(["ALT", "SHARED", "LAST SEEN"]).right_aligned(&[1]);
    for alt in &record.alts {
        table.row([
            alt.account.to_string(),
            alt.shared.to_string(),
            alt.last_seen.to_string(),
        ]);
    }
    table.write(out)
}

/// `mod note`.
pub(crate) fn noted(
    out: &mut dyn Write,
    note: &libretrv_admin::results::NoteInfo,
) -> io::Result<()> {
    writeln!(out, "note {} written by {}", note.id, clean(&note.author))
}

/// `mod deny`.
pub(crate) fn denied_made(
    out: &mut dyn Write,
    denied: &libretrv_admin::results::Denied,
) -> io::Result<()> {
    address_bans(out, &denied.bans)?;
    writeln!(
        out,
        "{} player(s) online from them logged off",
        denied.ended
    )
}

/// `mod denied` and `mod undeny`.
pub(crate) fn address_bans(
    out: &mut dyn Write,
    bans: &[libretrv_admin::results::AddressBanInfo],
) -> io::Result<()> {
    if bans.is_empty() {
        return writeln!(out, "no address bans");
    }
    let mut table =
        Table::new(["ID", "NETWORK", "ACCOUNT", "ENDS", "STATE", "REASON"]).right_aligned(&[0]);
    for ban in bans {
        let state = match (ban.in_force, &ban.lifted_at) {
            (true, _) => "in force".to_owned(),
            (false, Some(at)) => format!("lifted {at}"),
            (false, None) => "over".to_owned(),
        };
        table.row([
            ban.id.to_string(),
            clean(&ban.network),
            (ban.account.as_ref()).map_or_else(|| "-".to_owned(), ToString::to_string),
            (ban.ends_at.as_ref()).map_or_else(|| "for good".to_owned(), ToString::to_string),
            state,
            clean(&ban.reason),
        ]);
    }
    table.write(out)
}

/// `command`.
pub(crate) fn command_reply(
    out: &mut dyn Write,
    reply: &libretrv_admin::results::CommandReply,
) -> io::Result<()> {
    writeln!(out, "account {}: {}", reply.account, clean(&reply.reply))
}

/// `mod kick`.
pub(crate) fn kicked(
    out: &mut dyn Write,
    kicked: &libretrv_admin::results::Kicked,
) -> io::Result<()> {
    let to = match kicked.to {
        libretrv_admin::KickTo::Off => "logged off",
        libretrv_admin::KickTo::Hub => "sent to the hub",
    };
    writeln!(
        out,
        "account {}: {to} (kick {})",
        kicked.account, kicked.sanction
    )
}

/// `mod reports` and `mod resolve`.
pub(crate) fn reports(
    out: &mut dyn Write,
    reports: &[libretrv_admin::results::ReportInfo],
) -> io::Result<()> {
    if reports.is_empty() {
        return writeln!(out, "no spam reports");
    }
    let mut table = Table::new(["ID", "FILED", "REPORTER", "REPORTED", "OPEN", "OUTCOME"])
        .right_aligned(&[0, 4]);
    for report in reports {
        table.row([
            report.id.to_string(),
            report.created_at.to_string(),
            report.reporter.to_string(),
            report.reported.to_string(),
            report.against_open.to_string(),
            report
                .outcome
                .as_deref()
                .map_or_else(|| "open".to_owned(), clean),
        ]);
    }
    table.write(out)
}

/// `server say`.
pub(crate) fn announced(
    out: &mut dyn Write,
    announced: &libretrv_admin::results::Announced,
) -> io::Result<()> {
    writeln!(out, "the line went to {} player(s)", announced.players)
}

/// `server state`, `lock`, `unlock`, `motd` and `shutdown`.
pub(crate) fn server_state(
    out: &mut dyn Write,
    state: &libretrv_admin::results::ServerState,
) -> io::Result<()> {
    let locked = if state.locked {
        "locked to staff"
    } else {
        "open"
    };
    writeln!(out, "logins: {locked}")?;
    match &state.motd {
        Some(motd) => writeln!(out, "message of the day: {}", clean(motd))?,
        None => writeln!(out, "message of the day: none")?,
    }
    match &state.shutdown {
        Some(shutdown) => {
            let restart = if shutdown.restart { " (restart)" } else { "" };
            writeln!(
                out,
                "shutdown: at {} in {} s{restart}",
                shutdown.at, shutdown.seconds_left
            )?;
        }
        None => writeln!(out, "shutdown: none")?,
    }
    writeln!(out, "open spam reports: {}", state.open_reports)?;
    match state.max_players {
        Some(cap) => writeln!(
            out,
            "players: at most {cap}, {} in the login queue",
            state.login_queue
        ),
        None => writeln!(out, "players: no cap"),
    }
}

/// `account rename`.
pub(crate) fn renamed(
    out: &mut dyn Write,
    renamed: &libretrv_admin::results::Renamed,
) -> io::Result<()> {
    match &renamed.account.label {
        Some(_) => writeln!(out, "renamed {}", renamed.account)?,
        None => writeln!(
            out,
            "{} chooses a new name at the next login",
            renamed.account
        )?,
    }
    if renamed.ended > 0 {
        writeln!(
            out,
            "logged off to come back under it: {} session(s)",
            renamed.ended
        )?;
    }
    Ok(())
}

/// `account reclaim-names`.
pub(crate) fn reclaimed(
    out: &mut dyn Write,
    reclaimed: &libretrv_admin::results::Reclaimed,
) -> io::Result<()> {
    let what = if reclaimed.applied {
        "freed"
    } else {
        "would free (dry run; add --apply)"
    };
    writeln!(
        out,
        "names unused for {} days: {} {what}",
        reclaimed.days,
        reclaimed.accounts.len()
    )?;
    for account in &reclaimed.accounts {
        writeln!(out, "  {account}")?;
    }
    Ok(())
}

/// `server backup`.
pub(crate) fn backup(
    out: &mut dyn Write,
    backup: &libretrv_admin::results::BackupReport,
) -> io::Result<()> {
    writeln!(
        out,
        "backup written: {} ({} bytes); {} kept, {} removed",
        clean(&backup.path),
        backup.bytes,
        backup.kept,
        backup.removed
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_reports_list_their_slots() {
        use libretrv_admin::results::AccountLabel;
        use libretrv_admin::{AccountId, ContainerName};

        let report = InventoryReport {
            account: AccountLabel {
                id: AccountId(3),
                label: Some("Rick".to_owned()),
            },
            online: true,
            slots: vec![
                HeldItem {
                    container: ContainerName::Bag,
                    slot: 0,
                    prefab: Some("item/zq_potion".to_owned()),
                    count: 40,
                },
                HeldItem {
                    container: ContainerName::Chest1,
                    slot: 12,
                    prefab: None,
                    count: 0,
                },
            ],
            made: None,
        };
        let mut out = Vec::new();
        items_changed(&mut out, &report).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "changed 2 slot(s) of account #3 (Rick); its player sees it now\n\
             CONTAINER  SLOT  COUNT  ITEM\n\
             bag           0     40  item/zq_potion\n\
             chest1       12      0  (empty)\n"
        );
        let mut out = Vec::new();
        let empty = InventoryReport {
            slots: Vec::new(),
            online: false,
            ..report
        };
        items_held(&mut out, &empty).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "account #3 (Rick) holds nothing\n"
        );
    }

    #[test]
    fn tables_align_and_trim() {
        let mut table = Table::new(["ID", "NAME", "COUNT"]).right_aligned(&[2]);
        table.row(["#1".to_owned(), "hub".to_owned(), "5".to_owned()]);
        table.row(["#12".to_owned(), "adventure-1".to_owned(), "120".to_owned()]);
        let mut out = Vec::new();
        table.write(&mut out).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "ID   NAME         COUNT\n\
             #1   hub              5\n\
             #12  adventure-1    120\n"
        );
    }

    #[test]
    fn control_characters_are_escaped() {
        assert_eq!(clean("a\u{1b}[31mb"), "a\\u{1b}[31mb");
        assert_eq!(clean("x\ny"), "x\\u{a}y");
        assert_eq!(clean("\u{202e}evil"), "\\u{202e}evil");
        assert_eq!(clean("Ríck"), "Ríck");
    }

    #[test]
    fn json_escapes_raw_chars() {
        let value = serde_json::json!({
            "name": "\u{202e}evil\u{9b}31m\u{7f}\u{1b}[2J",
            "fine": "Ríck",
            "list": [1, "two"]
        });
        let text = serde_json::to_string_pretty(&value).unwrap();
        let safe = terminal_safe_json(&text);
        for raw in ['\u{202e}', '\u{9b}', '\u{7f}', '\u{1b}'] {
            assert!(!safe.contains(raw), "{raw:?} left raw in {safe}");
        }
        for escaped in ["\\u202e", "\\u009b", "\\u007f", "\\u001b"] {
            assert!(safe.contains(escaped), "{escaped} missing in {safe}");
        }
        assert!(safe.contains("Ríck") && safe.contains('\n'), "{safe}");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&safe).unwrap(),
            value
        );
    }

    fn sample_puppet() -> PuppetStatus {
        PuppetStatus {
            id: 1,
            account: libretrv_admin::AccountId(3),
            entity: 70_001,
            world: libretrv_admin::WorldId(1),
            visible: false,
            position: [10.46, 64.0, -3.25],
            yaw_degrees: 90.0,
            mode: "fighting".to_owned(),
            health_percent: Some(87.5),
            hits_dealt: 12,
            damage_dealt: 340,
            kills: 2,
            hits_taken: 5,
            energy: None,
            mobs: vec![
                libretrv_admin::results::SeenMob {
                    entity: 4_242,
                    asset_path: Some("mobs/trex".to_owned()),
                    position: [12.0, 64.0, -3.0],
                    distance: 1.54,
                    health: Some(120),
                    dying: false,
                },
                libretrv_admin::results::SeenMob {
                    entity: 4_243,
                    asset_path: None,
                    position: [30.0, 64.0, 0.0],
                    distance: 20.0,
                    health: None,
                    dying: true,
                },
            ],
            received: vec![
                MessageCount {
                    name: "SetHealthLocal".to_owned(),
                    count: 7,
                },
                MessageCount {
                    name: "EntityUpdate".to_owned(),
                    count: 420,
                },
            ],
            note: Some("fighting \u{1b}[31m #4242".to_owned()),
        }
    }

    #[test]
    fn puppet_status_renders_summary() {
        let mut out = Vec::new();
        puppet(&mut out, &sample_puppet()).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "puppet 1: account #3, entity 70001, world #1, hidden\n\
             mode fighting, position 10.5, 64.0, -3.2, yaw 90.0, health 87.5%\n\
             hits dealt 12, damage 340, kills 2, hits taken 5\n\
             note: fighting \\u{1b}[31m #4242\n\
             \n\
             ENTITY  ASSET PATH  DISTANCE  HEALTH  DYING\n\
             \x20 4242  mobs/trex        1.5     120  no\n\
             \x20 4243  -               20.0       -  yes\n\
             \n\
             RECEIVED        COUNT\n\
             EntityUpdate      420\n\
             SetHealthLocal      7\n"
        );

        let bare = PuppetStatus {
            health_percent: None,
            mobs: vec![],
            received: vec![],
            note: None,
            visible: true,
            ..sample_puppet()
        };
        let mut out = Vec::new();
        puppet_removed(&mut out, &bare).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "removed puppet 1, as it was last:\n\
             puppet 1: account #3, entity 70001, world #1, visible\n\
             mode fighting, position 10.5, 64.0, -3.2, yaw 90.0, health -\n\
             hits dealt 12, damage 340, kills 2, hits taken 5\n\
             \n\
             nothing seen\n\
             \n\
             no messages received\n"
        );
    }

    #[test]
    fn puppet_status_lists_top_messages() {
        let received = (0..20u64)
            .map(|n| MessageCount {
                name: format!("M{n:02}"),
                count: n,
            })
            .collect();
        let status = PuppetStatus {
            received,
            ..sample_puppet()
        };
        let mut out = Vec::new();
        puppet(&mut out, &status).unwrap();
        let text = String::from_utf8(out).unwrap();
        let listed: Vec<&str> = text
            .lines()
            .skip_while(|line| !line.starts_with("RECEIVED"))
            .skip(1)
            .collect();
        assert_eq!(listed.len(), TOP_RECEIVED + 1, "{text}");
        assert_eq!(listed[0], "M19          19");
        assert_eq!(listed[TOP_RECEIVED - 1], "M05           5");
        assert_eq!(listed[TOP_RECEIVED], "and 5 more message names");
    }

    #[test]
    fn puppet_list_is_a_table() {
        let mut out = Vec::new();
        puppets(&mut out, &[sample_puppet()]).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "ID  ACCOUNT  ENTITY  WORLD  VISIBLE  MODE      POSITION        HEALTH  KILLS  SEES\n\
             \x201  #3        70001  #1     no       fighting  10.5,64.0,-3.2   87.5%      2     2\n"
        );
        let mut out = Vec::new();
        puppets(&mut out, &[]).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "no puppets\n");
    }

    #[test]
    fn durations() {
        assert_eq!(duration(5), "5s");
        assert_eq!(duration(65), "1m 5s");
        assert_eq!(duration(3_725), "1h 2m 5s");
        assert_eq!(duration(90_061), "1d 1h 1m");
    }
}
