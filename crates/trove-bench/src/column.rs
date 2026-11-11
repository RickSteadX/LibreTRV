//! A column's folder: the troved.yaml its troved reads, a made-up hub entry, an empty secrets
//! folder and troved's temp folder, all private to the user. Nothing of a capture, a golden or the
//! owner's server is in it.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::{Value, json};
use trove_codec::generated::exe_103_457 as wire;
use trove_codec::typed::Message;
use trove_codec::{RawField, RawMessage};

use crate::folder::{private_dir, write_private};
use crate::{ADDRESS, Ports};

/// What a column's troved.yaml names besides the column's own files.
#[derive(Debug, Clone, Copy)]
pub struct ColumnSpec<'a> {
    /// The install's `Live` folder, read only.
    pub install: &'a Path,
    /// The repo's `protocol/` folder, read only.
    pub protocol: &'a Path,
    /// troved's ports.
    pub ports: Ports,
    /// The most players the column has in at once.
    pub players: usize,
}

/// A column's folder, `<run>/<name>/`.
#[derive(Debug, Clone)]
pub struct Column {
    /// `t01`, `f16`, ...
    pub name: String,
    /// The folder.
    pub dir: PathBuf,
}

impl Column {
    /// Makes the folder with `entry/`, `secrets/` and `tmp/` in it (each 0700), then writes
    /// troved.yaml and the hub entry (0600).
    pub fn create(run: &Path, name: &str, spec: &ColumnSpec<'_>) -> Result<Self> {
        let column = Self {
            name: name.to_owned(),
            dir: run.join(name),
        };
        for dir in ["", "entry", "secrets", "tmp"] {
            private_dir(&column.dir.join(dir), false)?;
        }
        write_private(&column.config(), &troved_yaml(&column, spec)?)?;
        write_private(&column.entry(), &synthetic_entry()?)?;
        Ok(column)
    }

    /// Its troved.yaml.
    pub fn config(&self) -> PathBuf {
        self.dir.join("troved.yaml")
    }

    /// The hub entry troved serves.
    pub fn entry(&self) -> PathBuf {
        self.dir.join("entry/hub.world-shared.jsonl")
    }

    /// troved's admin socket.
    pub fn socket(&self) -> PathBuf {
        self.dir.join("admin.sock")
    }

    /// troved's `TMPDIR` and `SQLITE_TMPDIR`.
    pub fn tmp(&self) -> PathBuf {
        self.dir.join("tmp")
    }

    /// troved's log, JSON lines.
    pub fn log(&self) -> PathBuf {
        self.dir.join("troved.log")
    }
}

/// The troved.yaml of `column`: [`ADDRESS`] only, no world expiring mid-run, a hit to 0 a
/// knockout so no walker stays dead, info logs as JSON lines (they carry timestamps), room for
/// every player's three connections from 127.0.0.1, and troved's defaults for the rest. troved
/// runs in the column's folder, so every path in it is absolute.
pub fn troved_yaml(column: &Column, spec: &ColumnSpec<'_>) -> Result<String> {
    let quoted = |path: &Path| -> Result<String> {
        let text = path
            .to_str()
            .with_context(|| format!("{} is not UTF-8", path.display()))?;
        Ok(serde_json::to_string(text)?)
    };
    let found = |path: &Path| {
        path.canonicalize()
            .with_context(|| format!("no {}", path.display()))
    };
    let install = quoted(&found(spec.install)?)?;
    let profiles = quoted(&found(&spec.protocol.join("profiles"))?)?;
    let schemas = quoted(&found(&spec.protocol.join("schemas"))?)?;
    let entry = quoted(&column.entry())?;
    let db = quoted(&column.dir.join("troved.db"))?;
    let socket = quoted(&column.socket())?;
    let secrets = quoted(&column.dir.join("secrets"))?;
    let Ports { as_port, port_base } = spec.ports;
    let connections = 4 * spec.players + 64;
    Ok(format!(
        r#"install: {{path: {install}}}
listen: {{as: ["{ADDRESS}:{as_port}"], world: ["{ADDRESS}"]}}
world:
  port_base: {port_base}
  public_world_address: "{ADDRESS}"
  lifetime: 0
  content: install
  entry_content: {entry}
  map_stream: false
  player_death: "off"
store: {{db_path: {db}}}
admin: {{socket: {socket}, group: null, chat_accounts: []}}
protocol: {{profiles_dir: {profiles}, schemas_dir: {schemas}, secrets_dir: {secrets}}}
access: {{allowed_cidrs: [127.0.0.0/8]}}
logging: {{level: info, format: json}}
limits: {{connections_per_ip: {connections}}}
"#
    ))
}

/// The made-up hub entry of troved's own tests (`HubEntry::synthetic`): a
/// `troveps-world-entry/2` file of two messages, `WORLD_DATA` naming world -81000 and the own
/// `WORLD_LOCAL_PLAYER_LOADED` of entity 4242, which troved builds the player into.
pub fn synthetic_entry() -> Result<String> {
    const OWN: u64 = 4_242;
    let line = |phase: &str, type_id: u32, field: RawField, kind: &str| -> Result<Value> {
        let bytes = RawMessage {
            type_id,
            fields: vec![field],
        }
        .encode()?;
        Ok(json!({
            "type": "message",
            "phase": phase,
            "type_id": format!("0x{type_id:08X}"),
            "bytes": base64(&bytes),
            "subst": [{"field": 0, "kind": kind}],
        }))
    };
    let (world, loaded) = (
        wire::WorldData::TYPE_ID,
        wire::WorldLocalPlayerLoaded::TYPE_ID,
    );
    let world_data = line("world_data", world, RawField::int(0, -81_000), "world")?;
    let mut own = line("player_loaded", loaded, RawField::uint(0, OWN), "entity")?;
    own["own_entity"] = "built".into();
    let records = [
        json!({
            "type": "meta",
            "format": "troveps-world-entry/2",
            "own_entity": OWN,
            "own_entity_source": "built",
            "complete": true,
        }),
        world_data,
        own,
        json!({"type": "end", "messages": 2}),
    ];
    Ok(records.iter().map(|record| format!("{record}\n")).collect())
}

/// `bytes` in standard base64 with padding, as trovecap writes an entry's messages.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let mut word = [0u8; 3];
        word[..chunk.len()].copy_from_slice(chunk);
        let n = u32::from(word[0]) << 16 | u32::from(word[1]) << 8 | u32::from(word[2]);
        for i in 0..4 {
            let sextet = (n >> (18 - 6 * i) & 63) as usize;
            out.push(if i <= chunk.len() {
                char::from(ALPHABET[sextet])
            } else {
                '='
            });
        }
    }
    out
}
