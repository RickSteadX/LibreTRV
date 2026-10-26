//! Human-readable output: aligned tables and one-line summaries.
//!
//! Every string that comes from troved passes through [`clean`], so control characters in
//! labels or notes cannot drive the terminal; `--json` output goes through
//! [`terminal_safe_json`] for the same reason.

use std::fmt::Write as _;
use std::io::{self, Write};

use trove_admin::results::{
    AccountSummary, ApplyReport, AuditEntry, HeldItem, ImportStatus, InventoryReport, MessageCount,
    PendingLogin, ProfileResetReport, ProtectedArea, PuppetStatus, ServerStatus, WorldAssignment,
    WorldProtectionReport, WorldPvpReport, WorldResetReport, WorldSummary, WorldTravel,
};

/// Message names `puppet status` lists, most received first.
const TOP_RECEIVED: usize = 15;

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
            world
                .tier
                .map_or_else(|| "-".to_owned(), |tier| tier.to_string()),
            world.seed.to_string(),
            world.areas.to_string(),
            world.players.to_string(),
            if world.pvp { "on" } else { "off" }.to_owned(),
            if world.protection { "on" } else { "off" }.to_owned(),
        ]);
    }
    table.write(out)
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
        if report.world.pvp { "on" } else { "off" },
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
        if report.world.protection { "on" } else { "off" },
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

/// `puppet add`, `puppet status`, `puppet act`: the puppet, the mobs it sees and the messages it
/// received most often.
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
        writeln!(out, "no mobs seen")?;
    } else {
        let mut table = Table::new(["MOB", "ASSET PATH", "DISTANCE", "HEALTH", "DYING"])
            .right_aligned(&[0, 2, 3]);
        for mob in &puppet.mobs {
            table.row([
                mob.entity.to_string(),
                or_dash(mob.asset_path.as_deref()),
                format!("{:.1}", mob.distance),
                or_dash(mob.health),
                yes_no(mob.dying).to_owned(),
            ]);
        }
        table.write(out)?;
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
        "MOBS",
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
            slot.prefab
                .as_deref()
                .map_or_else(|| "(empty)".to_owned(), clean),
        ]);
    }
    table.write(out)
}

/// `item grant`, `item remove`, `gear grant`, `gem grant`.
pub(crate) fn items_changed(out: &mut dyn Write, report: &InventoryReport) -> io::Result<()> {
    writeln!(
        out,
        "changed {} slot(s) of account {}; {}",
        report.slots.len(),
        clean(&report.account.to_string()),
        if report.online {
            "its player sees it now"
        } else {
            "stored for its next login"
        }
    )?;
    slots(out, &report.slots)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_reports_list_their_slots() {
        use trove_admin::results::AccountLabel;
        use trove_admin::{AccountId, ContainerName};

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

    fn sample_puppet() -> PuppetStatus {
        PuppetStatus {
            id: 1,
            account: trove_admin::AccountId(3),
            entity: 70_001,
            world: trove_admin::WorldId(1),
            visible: false,
            position: [10.46, 64.0, -3.25],
            yaw_degrees: 90.0,
            mode: "fighting".to_owned(),
            health_percent: Some(87.5),
            hits_dealt: 12,
            damage_dealt: 340,
            kills: 2,
            hits_taken: 5,
            mobs: vec![
                trove_admin::results::SeenMob {
                    entity: 4_242,
                    asset_path: Some("mobs/trex".to_owned()),
                    position: [12.0, 64.0, -3.0],
                    distance: 1.54,
                    health: Some(120),
                    dying: false,
                },
                trove_admin::results::SeenMob {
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
    fn puppet_status_renders_a_summary_its_mobs_and_messages() {
        let mut out = Vec::new();
        puppet(&mut out, &sample_puppet()).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "puppet 1: account #3, entity 70001, world #1, hidden\n\
             mode fighting, position 10.5, 64.0, -3.2, yaw 90.0, health 87.5%\n\
             hits dealt 12, damage 340, kills 2, hits taken 5\n\
             note: fighting \\u{1b}[31m #4242\n\
             \n\
             \x20MOB  ASSET PATH  DISTANCE  HEALTH  DYING\n\
             4242  mobs/trex        1.5     120  no\n\
             4243  -               20.0       -  yes\n\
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
             no mobs seen\n\
             \n\
             no messages received\n"
        );
    }

    #[test]
    fn puppet_status_lists_the_top_received_messages_only() {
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
            "ID  ACCOUNT  ENTITY  WORLD  VISIBLE  MODE      POSITION        HEALTH  KILLS  MOBS\n\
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
