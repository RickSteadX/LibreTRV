//! Append-only audit log.
//!
//! Every admin-initiated mutation and every import transition writes one row in the same
//! transaction as the change it describes. SQLite triggers reject `UPDATE`, `DELETE` and inserts
//! that reuse an existing id (`INSERT OR REPLACE`), so rows can only be appended. Targets name
//! local ids (`account:3`, `world:1`); notes may carry a masked Glyph id but never a full one, an
//! email, a ticket or a token.

use std::fmt;

use rusqlite::{Connection, params};
use time::OffsetDateTime;

use crate::Store;
use crate::error::{Result, StoreError};
use crate::ts::{self, Ts};

/// Who performed an audited action.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Actor {
    /// An operator using trvctl; trvd fills `uid`/`pid` from `SO_PEERCRED` on the admin
    /// socket, never from anything the caller sends.
    Admin {
        /// Peer user id.
        uid: u32,
        /// Peer process id.
        pid: u32,
    },
    /// trvd itself (relay staging, the automatic first import, housekeeping).
    Server {
        /// trvd's process id.
        pid: u32,
    },
}

impl Actor {
    /// The current process acting as the server.
    pub fn server() -> Self {
        Actor::Server {
            pid: std::process::id(),
        }
    }

    /// Whether this actor is an admin.
    pub fn is_admin(self) -> bool {
        matches!(self, Actor::Admin { .. })
    }

    /// Value of the `actor_kind` column.
    pub fn kind_str(self) -> &'static str {
        match self {
            Actor::Admin { .. } => "admin",
            Actor::Server { .. } => "server",
        }
    }

    fn uid(self) -> Option<u32> {
        match self {
            Actor::Admin { uid, .. } => Some(uid),
            Actor::Server { .. } => None,
        }
    }

    fn pid(self) -> u32 {
        match self {
            Actor::Admin { pid, .. } | Actor::Server { pid } => pid,
        }
    }
}

impl fmt::Display for Actor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Actor::Admin { uid, pid } => write!(f, "admin(uid={uid}, pid={pid})"),
            Actor::Server { pid } => write!(f, "server(pid={pid})"),
        }
    }
}

/// Content of an audit row; the timestamp and actor are added by the store.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuditRecord<'a> {
    /// Dotted action name, for example `world.protect` or `import.apply`.
    pub action: &'a str,
    /// What the action applied to, by local id (`account:3`, `world:1`).
    pub target: Option<&'a str>,
    /// Hex SHA-256 of the relevant state before the action, when meaningful.
    pub before_hash: Option<&'a str>,
    /// Hex SHA-256 of the relevant state after the action, when meaningful.
    pub after_hash: Option<&'a str>,
    /// Short human-readable summary. Must not contain Glyph ids, emails or secrets.
    pub note: Option<&'a str>,
}

/// A row of the audit log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditEntry {
    /// Monotonic row id (`AUTOINCREMENT`).
    pub id: i64,
    /// When the row was written (UTC).
    pub ts: OffsetDateTime,
    /// Who performed the action.
    pub actor: Actor,
    /// Dotted action name.
    pub action: String,
    /// Target, by local id.
    pub target: Option<String>,
    /// State digest before the action.
    pub before_hash: Option<String>,
    /// State digest after the action.
    pub after_hash: Option<String>,
    /// Human-readable summary.
    pub note: Option<String>,
}

/// Appends one audit row on `conn` (normally inside the caller's transaction) and returns its id.
pub(crate) fn append(conn: &Connection, actor: Actor, record: &AuditRecord<'_>) -> Result<i64> {
    if record.action.is_empty() {
        return Err(StoreError::InvalidInput(
            "audit action must not be empty".into(),
        ));
    }
    conn.prepare_cached(
        "INSERT INTO audit_log (ts, actor_kind, actor_uid, actor_pid, action, target, before_hash, after_hash, note)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    )?
    .execute(params![
            Ts(ts::now()),
            actor.kind_str(),
            actor.uid(),
            actor.pid(),
            record.action,
            record.target,
            record.before_hash,
            record.after_hash,
            record.note,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// [`append`] of a row that holds only `action`, `target` and `note`.
pub(crate) fn note(
    conn: &Connection,
    actor: Actor,
    action: &str,
    target: &str,
    note: &str,
) -> Result<i64> {
    let record = AuditRecord {
        action,
        target: Some(target),
        note: Some(note),
        ..AuditRecord::default()
    };
    append(conn, actor, &record)
}

fn entry_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AuditEntry> {
    let kind: String = row.get(2)?;
    let uid: Option<u32> = row.get(3)?;
    let pid: u32 = row.get(4)?;
    let actor = match (kind.as_str(), uid) {
        ("admin", Some(uid)) => Actor::Admin { uid, pid },
        ("server", None) => Actor::Server { pid },
        _ => {
            return Err(rusqlite::Error::FromSqlConversionFailure(
                2,
                rusqlite::types::Type::Text,
                format!(
                    "inconsistent audit actor {kind:?} (uid present: {})",
                    uid.is_some()
                )
                .into(),
            ));
        }
    };
    Ok(AuditEntry {
        id: row.get(0)?,
        ts: row.get::<_, Ts>(1)?.0,
        actor,
        action: row.get(5)?,
        target: row.get(6)?,
        before_hash: row.get(7)?,
        after_hash: row.get(8)?,
        note: row.get(9)?,
    })
}

/// Audit log operations; obtained from [`Store::audit`].
pub struct Audit<'s> {
    pub(crate) store: &'s mut Store,
}

impl Audit<'_> {
    /// Appends a row for an action the store does not audit itself (for example a trvd
    /// lifecycle event). Returns the new row id.
    pub fn record(&mut self, actor: Actor, record: &AuditRecord<'_>) -> Result<i64> {
        append(&self.store.conn, actor, record)
    }

    /// The last `n` rows, oldest first, optionally limited to actions starting with
    /// `action_prefix` (case-sensitive; `"import."` selects every import action).
    pub fn tail(&self, n: usize, action_prefix: Option<&str>) -> Result<Vec<AuditEntry>> {
        let limit = i64::try_from(n).unwrap_or(i64::MAX);
        let mut stmt = self.store.conn.prepare(
            "SELECT id, ts, actor_kind, actor_uid, actor_pid, action, target, before_hash, after_hash, note
             FROM audit_log
             WHERE ?1 IS NULL OR substr(action, 1, length(?1)) = ?1
             ORDER BY id DESC
             LIMIT ?2",
        )?;
        let mut entries = stmt
            .query_map(params![action_prefix, limit], entry_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        entries.reverse();
        Ok(entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn admin() -> Actor {
        Actor::Admin {
            uid: 1000,
            pid: 4242,
        }
    }

    #[test]
    fn update_and_delete_are_rejected() {
        let mut store = Store::open_in_memory().unwrap();
        let id = store
            .audit()
            .record(
                admin(),
                &AuditRecord {
                    action: "test.event",
                    note: Some("first"),
                    ..Default::default()
                },
            )
            .unwrap();

        let update = store
            .conn
            .execute(
                "UPDATE audit_log SET note = 'rewritten' WHERE id = ?1",
                [id],
            )
            .unwrap_err();
        assert!(
            update.to_string().contains("audit_log is append-only"),
            "{update}"
        );

        let delete = store
            .conn
            .execute("DELETE FROM audit_log WHERE id = ?1", [id])
            .unwrap_err();
        assert!(
            delete.to_string().contains("audit_log is append-only"),
            "{delete}"
        );

        let delete_all = store.conn.execute("DELETE FROM audit_log", []).unwrap_err();
        assert!(
            delete_all.to_string().contains("audit_log is append-only"),
            "{delete_all}"
        );

        // REPLACE deletes the conflicting row without firing delete triggers, and an upsert
        // turns into an update; neither may rewrite an existing row.
        for rewrite in [
            "INSERT OR REPLACE INTO audit_log (id, ts, actor_kind, actor_pid, action, note)
             VALUES (?1, '2026-01-01T00:00:00.000000Z', 'server', 1, 'forged', 'rewritten')",
            "REPLACE INTO audit_log (id, ts, actor_kind, actor_pid, action, note)
             VALUES (?1, '2026-01-01T00:00:00.000000Z', 'server', 1, 'forged', 'rewritten')",
            "INSERT INTO audit_log (id, ts, actor_kind, actor_pid, action, note)
             VALUES (?1, '2026-01-01T00:00:00.000000Z', 'server', 1, 'forged', 'rewritten')
             ON CONFLICT (id) DO UPDATE SET note = excluded.note",
        ] {
            let err = store.conn.execute(rewrite, [id]).unwrap_err();
            assert!(
                err.to_string().contains("audit_log is append-only"),
                "{rewrite}: {err}"
            );
        }

        let entries = store.audit().tail(10, None).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].note.as_deref(), Some("first"));
        assert_eq!(entries[0].actor, admin());

        // Plain appends still work, with or without an OR REPLACE clause.
        store
            .conn
            .execute(
                "INSERT OR REPLACE INTO audit_log (ts, actor_kind, actor_pid, action)
                 VALUES ('2026-01-01T00:00:00.000000Z', 'server', 1, 'appended')",
                [],
            )
            .unwrap();
        let actions: Vec<String> = store
            .audit()
            .tail(10, None)
            .unwrap()
            .into_iter()
            .map(|entry| entry.action)
            .collect();
        assert_eq!(actions, ["test.event", "appended"]);
    }

    #[test]
    fn tail_orders_oldest_first_and_filters_by_prefix() {
        let mut store = Store::open_in_memory().unwrap();
        for action in [
            "world.create",
            "import.arm",
            "world.protect",
            "import.apply",
            "import_x",
        ] {
            store
                .audit()
                .record(
                    Actor::Server { pid: 1 },
                    &AuditRecord {
                        action,
                        ..Default::default()
                    },
                )
                .unwrap();
        }
        let actions =
            |entries: Vec<AuditEntry>| entries.into_iter().map(|e| e.action).collect::<Vec<_>>();

        assert_eq!(
            actions(store.audit().tail(2, None).unwrap()),
            ["import.apply", "import_x"]
        );
        assert_eq!(
            actions(store.audit().tail(10, Some("import.")).unwrap()),
            ["import.arm", "import.apply"]
        );
        assert_eq!(
            actions(store.audit().tail(1, Some("world.")).unwrap()),
            ["world.protect"]
        );
        assert!(store.audit().tail(0, None).unwrap().is_empty());
    }

    #[test]
    fn actor_round_trips() {
        let mut store = Store::open_in_memory().unwrap();
        store
            .audit()
            .record(
                admin(),
                &AuditRecord {
                    action: "a",
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .audit()
            .record(
                Actor::Server { pid: 7 },
                &AuditRecord {
                    action: "b",
                    ..Default::default()
                },
            )
            .unwrap();
        let entries = store.audit().tail(2, None).unwrap();
        assert_eq!(entries[0].actor, admin());
        assert_eq!(entries[1].actor, Actor::Server { pid: 7 });
    }

    #[test]
    fn empty_action_is_rejected() {
        let mut store = Store::open_in_memory().unwrap();
        let err = store
            .audit()
            .record(admin(), &AuditRecord::default())
            .unwrap_err();
        assert!(matches!(err, StoreError::InvalidInput(_)));
    }
}
