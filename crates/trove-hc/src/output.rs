//! Text or JSON-lines output on stdout.
//!
//! Nothing printed holds a key, a ticket, a session token, an account id or an email: stage
//! records carry type names, lengths and timings, events carry entity ids and positions, and the
//! start line names the build and where the keys came from.

use std::fmt::{Arguments, Display};
use std::io::Write;

use serde_json::{Value, json};
use trove_client::{
    CheckedTarget, CloseSummary, Event, Movement, Session, Stage, StageRecord, choices,
};
use trove_schema::Profile;

use crate::keys::KeySource;

/// `println!` without its panic: a script that stops reading (`trove-hc ... --json | head -1`)
/// closes the pipe, and the run should still end normally, so write errors are ignored.
macro_rules! outln {
    ($($arg:tt)*) => {
        write_line(&mut std::io::stdout().lock(), format_args!($($arg)*))
    };
}

/// `eprintln!` without its panic, for the same reason.
macro_rules! errln {
    ($($arg:tt)*) => {
        write_line(&mut std::io::stderr().lock(), format_args!($($arg)*))
    };
}

fn write_line(to: &mut impl Write, args: Arguments<'_>) {
    let _ = to.write_fmt(args).and_then(|()| to.write_all(b"\n"));
}

/// Where output goes and in which form.
#[derive(Debug, Clone, Copy)]
pub struct Out {
    json: bool,
}

impl Out {
    pub fn new(json: bool) -> Self {
        Self { json }
    }

    fn line(&self, value: &Value) {
        match serde_json::to_string(value) {
            Ok(text) => outln!("{text}"),
            Err(error) => outln!(r#"{{"kind":"error","error":"cannot print a line: {error}"}}"#),
        }
    }

    /// The run's start: destination, build, key source.
    pub fn start(&self, command: &str, target: &CheckedTarget, profile: &Profile, keys: KeySource) {
        let addrs: Vec<String> = target.addrs().iter().map(ToString::to_string).collect();
        let rules: Vec<&str> = target.addrs().iter().map(|a| a.rule()).collect();
        if self.json {
            self.line(&json!({
                "kind": "start",
                "command": command,
                "as": target.display(),
                "addresses": addrs,
                "rules": rules,
                "build": profile.build,
                "profile_status": format!("{:?}", profile.status).to_lowercase(),
                "version": profile.version_check.value,
                "keys": keys,
            }));
        } else {
            outln!(
                "trove-hc {command}: auth server {} ({}), build {} ({:?}), version {}, keys from {}",
                target.display(),
                rules.join(", "),
                profile.build,
                profile.status,
                profile.version_check.value,
                match keys {
                    KeySource::Install => "the install (digests match the profile)",
                    KeySource::Secrets => "the secrets file (digests match the profile)",
                }
            );
        }
    }

    /// One stage record.
    pub fn stage(&self, record: &StageRecord) {
        if self.json {
            let mut value = serde_json::to_value(record).unwrap_or(Value::Null);
            if let Value::Object(map) = &mut value {
                map.insert("kind".to_owned(), Value::from("stage"));
            }
            self.line(&value);
            return;
        }
        let ms = |v: Option<u64>| v.map_or_else(|| "-".to_owned(), |v| format!("{v} ms"));
        outln!(
            "  {:<16} start {:>8}  took {:>8}",
            record.stage.name(),
            ms(record.started_ms),
            ms(record.duration_ms())
        );
        let sent = record.sent.iter().map(|r| ('>', r));
        let received = record.received.iter().map(|r| ('<', r));
        let mut lines: Vec<_> = sent.chain(received).collect();
        lines.sort_by_key(|(_, r)| r.at_ms);
        for (arrow, r) in lines {
            outln!(
                "      {arrow} {:<8} {:<28} {:<10} {:>7} B  @{} ms",
                r.conn.name(),
                r.label(),
                format!("{:?}", r.frame).to_lowercase(),
                r.len,
                r.at_ms
            );
        }
        if record.omitted > 0 {
            outln!("      ({} more records omitted)", record.omitted);
        }
        for note in &record.notes {
            outln!("      note: {note}");
        }
        if let Some(error) = &record.error {
            outln!("      error: {error}");
        }
    }

    /// The trace of every stage that started.
    pub fn trace(&self, session: &Session) {
        for record in session.trace().started() {
            self.stage(record);
        }
    }

    /// The login is complete.
    pub fn in_game(&self, session: &Session) {
        let world = session.world_address().map(ToString::to_string);
        if self.json {
            self.line(&json!({
                "kind": "in_game",
                "elapsed_ms": session.elapsed_ms(),
                "entity_id": session.own_entity_id(),
                "position": session.own_position(),
                "world": world,
                "world_id": session.world_id(),
                "world_kind": session.world_kind(),
                "chat_channels": session.chat_channels(),
            }));
        } else {
            outln!(
                "in game after {} ms as entity {} at {} (world {}, id {}, kind {}, {} chat channels)",
                session.elapsed_ms(),
                session
                    .own_entity_id()
                    .map_or_else(|| "?".to_owned(), |e| e.to_string()),
                session.own_position().map_or_else(
                    || "an unknown position".to_owned(),
                    |p| format!("({:.2}, {:.2}, {:.2})", p.x, p.y, p.z)
                ),
                world.as_deref().unwrap_or("?"),
                session
                    .world_id()
                    .map_or_else(|| "none".to_owned(), |id| id.to_string()),
                session
                    .world_kind()
                    .map_or_else(|| "none".to_owned(), |kind| kind.to_string()),
                session.chat_channels().len(),
            );
        }
    }

    /// An event.
    pub fn event(&self, at_ms: u64, event: &Event) {
        if self.json {
            self.line(&json!({ "kind": "event", "at_ms": at_ms, "event": event }));
        } else {
            let text = serde_json::to_string(event).unwrap_or_default();
            outln!("[{at_ms:>7} ms] event {text}");
        }
    }

    /// A movement step that went out.
    pub fn moved(&self, at_ms: u64, step: u32, movement: &Movement) {
        if self.json {
            self.line(
                &json!({ "kind": "moved", "at_ms": at_ms, "step": step, "movement": movement }),
            );
        } else {
            let p = movement.position;
            outln!(
                "[{at_ms:>7} ms] step {step}: position ({:.2}, {:.2}, {:.2})",
                p.x,
                p.y,
                p.z
            );
        }
    }

    /// A class switch that went out (`SetClass`).
    pub fn class_sent(&self, at_ms: u64, class: i64) {
        let name = choices::class_name(class);
        if self.json {
            self.line(&json!({ "kind": "class", "at_ms": at_ms, "class": class, "name": name }));
        } else {
            outln!(
                "[{at_ms:>7} ms] SetClass {class} ({}) sent",
                name.unwrap_or("a number S1 did not show")
            );
        }
    }

    /// A failure, with the stage it happened in.
    pub fn error(&self, stage: Option<Stage>, error: &dyn Display) {
        if self.json {
            self.line(&json!({
                "kind": "error",
                "stage": stage.map(Stage::name),
                "error": error.to_string(),
            }));
        } else {
            match stage {
                Some(stage) => errln!("trove-hc: failed in stage {stage}: {error}"),
                None => errln!("trove-hc: {error}"),
            }
        }
    }

    /// The session was closed.
    pub fn closed(&self, summary: &CloseSummary) {
        if self.json {
            let mut value = serde_json::to_value(summary).unwrap_or(Value::Null);
            if let Value::Object(map) = &mut value {
                map.insert("kind".to_owned(), Value::from("closed"));
            }
            self.line(&value);
        } else {
            outln!(
                "closed after {} ms ({}{})",
                summary.elapsed_ms,
                if summary.clean {
                    "clean"
                } else {
                    "the server did not close its side in time"
                },
                if summary.events_dropped > 0 {
                    format!(", {} events dropped", summary.events_dropped)
                } else {
                    String::new()
                }
            );
        }
    }
}
