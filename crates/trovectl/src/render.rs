//! Human-readable output: aligned tables and one-line summaries.
//!
//! Every string that comes from troved passes through [`clean`], so control characters in
//! labels or notes cannot drive the terminal; `--json` output goes through
//! [`terminal_safe_json`] for the same reason.

use std::fmt::Write as _;
use std::io::{self, Write};

use trove_admin::results::{
    AccountSummary, ApplyReport, AuditEntry, ImportStatus, PendingLogin, ProtectedArea,
    ServerStatus, WorldResetReport, WorldSummary,
};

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
        "troved {}, up {}, protocol profile {}",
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

/// `account list`.
pub(crate) fn accounts(out: &mut dyn Write, accounts: &[AccountSummary]) -> io::Result<()> {
    if accounts.is_empty() {
        return writeln!(out, "no accounts");
    }
    let mut table = Table::new([
        "ID",
        "LABEL",
        "GLYPH ID",
        "ALLOWED",
        "IMPORT",
        "IMPORTED AT",
    ]);
    for account in accounts {
        table.row([
            account.id.to_string(),
            or_dash(account.label.as_deref()),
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
        return writeln!(out, "no refused logins");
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
    let mut table =
        Table::new(["ID", "NAME", "KIND", "SEED", "AREAS", "PLAYERS"]).right_aligned(&[3, 4, 5]);
    for world in worlds {
        table.row([
            world.id.to_string(),
            world.name.clone(),
            world.kind.to_string(),
            world.seed.to_string(),
            world.areas.to_string(),
            world.players.to_string(),
        ]);
    }
    table.write(out)
}

/// `world create`.
pub(crate) fn world_created(out: &mut dyn Write, world: &WorldSummary) -> io::Result<()> {
    writeln!(
        out,
        "created world {} {} ({}, seed {})",
        world.id,
        clean(&world.name),
        world.kind,
        world.seed
    )
}

/// `world reset`.
pub(crate) fn world_reset(out: &mut dyn Write, report: &WorldResetReport) -> io::Result<()> {
    writeln!(
        out,
        "reset world {} {}: {} block edits discarded",
        report.world.id,
        clean(&report.world.name),
        report.chunk_edits_removed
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn json_output_escapes_what_serde_json_leaves_raw() {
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

    #[test]
    fn durations() {
        assert_eq!(duration(5), "5s");
        assert_eq!(duration(65), "1m 5s");
        assert_eq!(duration(3_725), "1h 2m 5s");
        assert_eq!(duration(90_061), "1d 1h 1m");
    }
}
