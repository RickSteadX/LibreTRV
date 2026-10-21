//! A world entry as the official server sent it, replayed with troved's own values
//! ([`CapturedEntryContent`]), with or without the own entity (formats `troveps-world-entry/1` and
//! `/2`).

use std::collections::HashSet;
use std::fmt;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

use bytes::Bytes;
use serde::Deserialize;
use trove_codec::typed::Message;
use trove_codec::wire::{Reader, put_varint, zigzag_encode};
use trove_codec::{ParseLimits, RawField, RawMessage, RawValue};

use super::{EntryContext, WorldEntryContent, wire};
use crate::protocol;

/// The format name in the `meta` record of an entry with the captured own entity.
pub const FORMAT: &str = "troveps-world-entry/1";

/// The format name in the `meta` record of the shared entry `trovecap profile-template` writes:
/// the `/1` messages with field 2 of the own `WORLD_LOCAL_PLAYER_LOADED` taken out, that line
/// marked `"own_entity": "template"`, and the meta record naming `"own_entity_source":
/// "profile-template"` (crates/trove-tools/src/profiletemplate.rs).
pub const SHARED_FORMAT: &str = "troveps-world-entry/2";

/// The `own_entity_source` of a [`SHARED_FORMAT`] meta record.
const OWN_ENTITY_SOURCE: &str = "profile-template";

/// The `own_entity` marking of the own-entity line of a [`SHARED_FORMAT`] file.
const OWN_ENTITY_TEMPLATE: &str = "template";

/// The field of `WORLD_LOCAL_PLAYER_LOADED` that holds the own entity.
pub(super) const OWN_ENTITY_FIELD: u32 = 2;

/// Largest content file read (S1's hub entries are about 3 MiB, and their map columns, had
/// redaction kept them, would add about 0.6 MiB).
const MAX_FILE: u64 = 16 << 20;

/// How each message of the file is parsed. S1's hub entry holds at most 6 fields per message and
/// nothing nested; these bounds leave room for other entries.
const MESSAGE_LIMITS: ParseLimits = ParseLimits {
    max_fields: 4096,
    max_depth: 8,
    max_messages: 1,
};

/// Most field slots of all messages together (S1's hub entry: 2,602). A parsed field costs some
/// 50 times its byte on the wire, so this, not [`MAX_FILE`], bounds what a file of tiny fields
/// makes troved allocate.
const MAX_FIELDS: usize = 1 << 16;

/// Why a content file cannot be used. Descriptions hold the path, line numbers, field numbers and
/// type ids only.
#[derive(Debug, thiserror::Error)]
pub enum CapturedError {
    /// The file cannot be read.
    #[error("{}: {source}", path.display())]
    Io {
        /// The file.
        path: PathBuf,
        /// The error.
        #[source]
        source: std::io::Error,
    },
    /// The file is not a usable `troveps-world-entry/1` or `/2` file.
    #[error("{}: {reason}", path.display())]
    Format {
        /// The file.
        path: PathBuf,
        /// What is wrong (fixed text and numbers).
        reason: String,
    },
}

/// What a loaded content file holds, by counts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct CapturedSummary {
    /// Messages sent on the map-data connection, at the channel join and after `WORLD_READY`.
    pub map_data: usize,
    /// See [`CapturedSummary::map_data`].
    pub world_data: usize,
    /// See [`CapturedSummary::map_data`].
    pub player_loaded: usize,
    /// Their bytes.
    pub bytes: u64,
    /// Map-data columns taken from later in the capture for ones redaction dropped.
    pub filled: usize,
    /// Whether trovecap found the entry complete (nothing of it dropped by redaction).
    pub complete: bool,
    /// Messages of the entry that redaction dropped, as trovecap counted them.
    pub dropped: u64,
    /// Whether the file is a shared entry without the own entity (`troveps-world-entry/2`),
    /// which a profile template completes.
    pub own_entity_from_template: bool,
}

impl fmt::Display for CapturedSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} messages ({} map data, {} world data, {} after WORLD_READY), {} bytes, {}",
            self.map_data + self.world_data + self.player_loaded,
            self.map_data,
            self.world_data,
            self.player_loaded,
            self.bytes,
            if self.complete {
                "complete"
            } else {
                "incomplete"
            }
        )?;
        if self.dropped > 0 {
            write!(f, ", {} dropped by redaction", self.dropped)?;
        }
        if self.filled > 0 {
            write!(f, ", {} stand-in map columns", self.filled)?;
        }
        if self.own_entity_from_template {
            f.write_str(", own entity from a profile template")?;
        }
        Ok(())
    }
}

/// A field troved fills in, by field number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Subst {
    /// An integer holding an entity id.
    Entity(u32),
    /// Bytes starting with one byte and the zigzag varint of an entity id.
    EntityHeader(u32),
    /// Bytes holding an entity id as eight little-endian bytes at an offset.
    EntityFixed64(u32, usize),
    /// An integer holding the world id.
    World(u32),
    /// Bytes holding the world id as eight little-endian bytes at an offset.
    WorldFixed64(u32, usize),
    /// An integer holding the player's Glyph account id.
    Account(u32),
}

/// One message as captured, and the fields to fill in.
struct Captured {
    message: RawMessage,
    subst: Vec<Subst>,
}

/// The phases, in the order of [`WorldEntryContent`]'s methods.
const MAP_DATA: usize = 0;
const WORLD_DATA: usize = 1;
const PLAYER_LOADED: usize = 2;

/// A world entry as the official server sent it, replayed with troved's own values.
///
/// `trovecap world-entry` cuts the server's messages of one world entry out of a redacted capture
/// into a content file (format `troveps-world-entry/1`, documented in
/// crates/trove-tools/src/worldentry.rs): each message byte for byte, the phase troved sends it
/// in, and the fields that differ per session. [`CapturedEntryContent::load`] reads such a file
/// once; every entry then gets copies with these fields filled in:
///
/// - **Entity ids.** The capture's own entity id becomes the entry's. Should the entry's id be one
///   the capture gave another entity (troved counts players from 1, the capture's services use 1
///   to 42), that entity gets the capture's own id instead, so no two entities share an id at the
///   places the file names: integer fields, entity headers and the eight-byte copies inside the
///   own entity. Ids the capture holds elsewhere stay as they are; troved's other players should
///   get ids above [`CapturedEntryContent::max_entity_id`].
/// - **The world id**, as troved puts it on the wire ([`EntryContext::wire_world_id`]).
/// - **Account ids** (`WORLD_PERMISSION_STATE` field 0 in S1) become the player's Glyph account
///   id, which the official server sent the player there.
///
/// If the file has no `WORLD_MAP_DATA`, the map data ends with the empty one of
/// [`super::MinimalEntryContent`], which P1 waits for before `WORLD_READY`.
///
/// A `/1` file holds the owner's whole profile (`WORLD_LOCAL_PLAYER_LOADED` field 2). A `/2` file
/// (`troveps-world-entry/2`) is the same entry without it: its own `WORLD_LOCAL_PLAYER_LOADED`
/// lacks field 2, which [`super::AssembledEntryContent`] renders from a profile template per
/// player. troved only reads either; `Debug`, [`CapturedSummary`] and every error describe it by
/// counts, line numbers and type ids, never by content.
pub struct CapturedEntryContent {
    phases: [Vec<Captured>; 3],
    /// In a `/2` file, the position in the `player_loaded` phase of the own
    /// `WORLD_LOCAL_PLAYER_LOADED`, which lacks field 2.
    own_line: Option<usize>,
    /// The entity id the capture gave the player.
    own_entity: u64,
    /// Every entity id at a place the file names, the own one included.
    entities: HashSet<u64>,
    /// Field slots of the messages read so far ([`MAX_FIELDS`]).
    fields: usize,
    summary: CapturedSummary,
}

impl fmt::Debug for CapturedEntryContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CapturedEntryContent")
            .field("summary", &self.summary)
            .field("entities", &self.entities.len())
            .finish_non_exhaustive()
    }
}

#[derive(Deserialize)]
struct TypeOnly {
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
struct MetaLine {
    format: String,
    #[serde(default)]
    complete: bool,
    own_entity: Option<u64>,
    #[serde(default)]
    missing: Vec<MissingLine>,
    #[serde(default)]
    own_entity_source: Option<String>,
}

#[derive(Deserialize)]
struct MissingLine {
    count: u64,
}

#[derive(Deserialize)]
struct MessageLine {
    phase: String,
    type_id: String,
    bytes: String,
    #[serde(default)]
    subst: Vec<SubstLine>,
    #[serde(default)]
    fill: bool,
    /// `"template"` on the own-entity line of a `/2` file.
    #[serde(default)]
    own_entity: Option<String>,
}

#[derive(Deserialize)]
struct SubstLine {
    field: u32,
    kind: String,
    at: Option<usize>,
}

#[derive(Deserialize)]
struct EndLine {
    messages: u64,
}

impl CapturedEntryContent {
    /// Reads a content file written by `trovecap world-entry` (`/1`) or `trovecap
    /// profile-template` (`/2`).
    ///
    /// # Errors
    ///
    /// [`CapturedError::Io`] when the file cannot be read; [`CapturedError::Format`] when it is
    /// not a complete `troveps-world-entry/1` or `/2` file, is larger than 16 MiB, a message does
    /// not parse within 4096 fields and 8 levels or re-encode to its own bytes, the messages hold
    /// more than 65,536 fields together, a substitution names a field the message does not have,
    /// the entry lacks `WORLD_DATA` or the own `WORLD_LOCAL_PLAYER_LOADED`, or (in a `/2` file)
    /// the own-entity line is not marked, marked twice, or still holds field 2.
    pub fn load(path: &Path) -> Result<Self, CapturedError> {
        let io = |source| CapturedError::Io {
            path: path.to_path_buf(),
            source,
        };
        let bad = |reason: String| CapturedError::Format {
            path: path.to_path_buf(),
            reason,
        };
        let file = File::open(path).map_err(io)?;
        let size = file.metadata().map_err(io)?.len();
        if size > MAX_FILE {
            return Err(bad(format!("larger than {} MiB", MAX_FILE >> 20)));
        }
        let mut lines = BufReader::new(file.take(MAX_FILE)).lines().enumerate();
        let mut next = || -> Result<Option<(usize, String)>, CapturedError> {
            match lines.next() {
                None => Ok(None),
                Some((n, line)) => line.map(|line| Some((n + 1, line))).map_err(io),
            }
        };
        let (_, first) = next()?.ok_or_else(|| bad("empty file".to_owned()))?;
        let meta: MetaLine = parse_line(&first, "meta").map_err(|e| bad(format!("line 1: {e}")))?;
        let shared = match meta.format.as_str() {
            FORMAT => false,
            SHARED_FORMAT => true,
            _ => return Err(bad(format!("not a {FORMAT} or {SHARED_FORMAT} file"))),
        };
        if shared && meta.own_entity_source.as_deref() != Some(OWN_ENTITY_SOURCE) {
            return Err(bad(format!(
                "a {SHARED_FORMAT} file whose meta record does not name {OWN_ENTITY_SOURCE:?} as \
                 the own entity's source"
            )));
        }
        let own_entity = meta
            .own_entity
            .ok_or_else(|| bad("the meta record names no own entity".to_owned()))?;
        let mut content = Self {
            phases: Default::default(),
            own_line: None,
            own_entity,
            entities: HashSet::from([own_entity]),
            fields: 0,
            summary: CapturedSummary {
                complete: meta.complete,
                dropped: meta.missing.iter().map(|m| m.count).sum(),
                own_entity_from_template: shared,
                ..CapturedSummary::default()
            },
        };
        let mut read = 0u64;
        let mut ended = false;
        while let Some((n, line)) = next()? {
            if line.trim().is_empty() {
                continue;
            }
            if ended {
                return Err(bad(format!("line {n}: a record after the end record")));
            }
            let kind: TypeOnly = serde_json::from_str(&line)
                .map_err(|e| bad(format!("line {n}: {}", json_problem(&e))))?;
            match kind.kind.as_str() {
                "message" => {
                    let record: MessageLine =
                        parse_line(&line, "message").map_err(|e| bad(format!("line {n}: {e}")))?;
                    content
                        .add(record, shared)
                        .map_err(|e| bad(format!("line {n}: {e}")))?;
                    read += 1;
                }
                "end" => {
                    let end: EndLine =
                        parse_line(&line, "end").map_err(|e| bad(format!("line {n}: {e}")))?;
                    if end.messages != read {
                        return Err(bad(format!(
                            "the end record counts {} messages, the file holds {read}",
                            end.messages
                        )));
                    }
                    ended = true;
                }
                _ => return Err(bad(format!("line {n}: unknown record type"))),
            }
        }
        if !ended {
            return Err(bad("no end record: the file is incomplete".to_owned()));
        }
        content.check().map_err(bad)?;
        Ok(content)
    }

    /// Adds one message record; `shared` for a `/2` file.
    fn add(&mut self, record: MessageLine, shared: bool) -> Result<(), String> {
        let phase = match record.phase.as_str() {
            "map_data" => MAP_DATA,
            "world_data" => WORLD_DATA,
            "player_loaded" => PLAYER_LOADED,
            _ => return Err("unknown phase".to_owned()),
        };
        let bytes = decode_base64(&record.bytes).ok_or("the message is not valid base64")?;
        let message = RawMessage::parse_with(Bytes::from(bytes.clone()), MESSAGE_LIMITS)
            .map_err(|anomaly| format!("the message does not parse ({anomaly})"))?;
        self.fields += message.slots();
        if self.fields > MAX_FIELDS {
            return Err(format!(
                "the messages up to here hold more than {MAX_FIELDS} fields"
            ));
        }
        if format!("0x{:08X}", message.type_id) != record.type_id {
            return Err(format!(
                "the message is of type 0x{:08X}, the record says another",
                message.type_id
            ));
        }
        if message.encode().ok().as_deref() != Some(bytes.as_slice()) {
            return Err(format!(
                "message 0x{:08X} does not re-encode to its own bytes",
                message.type_id
            ));
        }
        if let Some(marking) = &record.own_entity {
            self.mark_own_line(&message, &record, marking, phase, shared)?;
        }
        let mut subst = Vec::with_capacity(record.subst.len());
        for line in &record.subst {
            let s = match (line.kind.as_str(), line.at) {
                ("entity", _) => Subst::Entity(line.field),
                ("entity_header", _) => Subst::EntityHeader(line.field),
                ("entity_fixed64", Some(at)) => Subst::EntityFixed64(line.field, at),
                ("world", _) => Subst::World(line.field),
                ("world_fixed64", Some(at)) => Subst::WorldFixed64(line.field, at),
                ("account", _) => Subst::Account(line.field),
                _ => return Err(format!("unknown substitution on field {}", line.field)),
            };
            let id = captured_entity(&message, s).map_err(|reason| {
                format!(
                    "message 0x{:08X}: field {}: {reason}",
                    message.type_id, line.field
                )
            })?;
            self.entities.extend(id);
            subst.push(s);
        }
        self.summary.bytes += bytes.len() as u64;
        self.summary.filled += usize::from(record.fill);
        match phase {
            MAP_DATA => self.summary.map_data += 1,
            WORLD_DATA => self.summary.world_data += 1,
            _ => self.summary.player_loaded += 1,
        }
        self.phases[phase].push(Captured { message, subst });
        Ok(())
    }

    /// Notes the own-entity line of a `/2` file: one `WORLD_LOCAL_PLAYER_LOADED` after
    /// `WORLD_READY`, marked `"template"`, without field 2 and without substitutions in it.
    fn mark_own_line(
        &mut self,
        message: &RawMessage,
        record: &MessageLine,
        marking: &str,
        phase: usize,
        shared: bool,
    ) -> Result<(), String> {
        if !shared {
            return Err(format!(
                "an own-entity marking, which only a {SHARED_FORMAT} file has"
            ));
        }
        if marking != OWN_ENTITY_TEMPLATE {
            return Err("an unknown own-entity marking".to_owned());
        }
        if phase != PLAYER_LOADED || message.type_id != wire::WorldLocalPlayerLoaded::TYPE_ID {
            return Err(
                "the own-entity marking is on another message than a WORLD_LOCAL_PLAYER_LOADED \
                 after WORLD_READY"
                    .to_owned(),
            );
        }
        if message.field(OWN_ENTITY_FIELD).is_some()
            || record.subst.iter().any(|s| s.field == OWN_ENTITY_FIELD)
        {
            return Err(format!(
                "the own-entity line of a {SHARED_FORMAT} file still holds field \
                 {OWN_ENTITY_FIELD}, the own entity"
            ));
        }
        if self.own_line.is_some() {
            return Err("a second own-entity line".to_owned());
        }
        self.own_line = Some(self.phases[PLAYER_LOADED].len());
        Ok(())
    }

    /// The entry needs `WORLD_DATA` at the join and the own `WORLD_LOCAL_PLAYER_LOADED`.
    fn check(&self) -> Result<(), String> {
        if !self.phases[WORLD_DATA]
            .iter()
            .any(|c| c.message.type_id == wire::WorldData::TYPE_ID)
        {
            return Err("no WORLD_DATA before WORLD_READY".to_owned());
        }
        let own = self.phases[PLAYER_LOADED].iter().any(|c| {
            c.message.type_id == wire::WorldLocalPlayerLoaded::TYPE_ID
                && c.subst.contains(&Subst::Entity(0))
                && protocol::parse_local_player_loaded(&c.message) == Some(self.own_entity)
        });
        if !own {
            return Err(
                "no WORLD_LOCAL_PLAYER_LOADED of the own entity after WORLD_READY".to_owned(),
            );
        }
        if self.summary.own_entity_from_template {
            let marked = self
                .own_line
                .and_then(|at| self.phases[PLAYER_LOADED].get(at));
            let own = marked.is_some_and(|c| {
                c.subst.contains(&Subst::Entity(0))
                    && protocol::parse_local_player_loaded(&c.message) == Some(self.own_entity)
            });
            if !own {
                return Err(format!(
                    "no own-entity line marked {OWN_ENTITY_TEMPLATE:?} for the own entity's \
                     WORLD_LOCAL_PLAYER_LOADED"
                ));
            }
        }
        Ok(())
    }

    /// Adds to the map-data phase every column the entry's column manifest
    /// (`MAPDATA_COLUMN_MANIFEST`) lists but the phase does not carry, from `columns` (the captured
    /// map columns), as the file holds it, its owner (fields 4 and 5,
    /// docs/research/protocol-map/mining.md section 2.3) included. A column of a file written
    /// before `trovecap map-columns` kept owners has no field 4 and gets the one the phase's own
    /// columns carry, as the entry sent it. Returns how many were added and how many listed
    /// columns are still missing. The client waits for every
    /// listed column before it leaves "Entering World" (OBSERVED: with two of 64 missing it stayed
    /// at 96 %, 2026-10-22); `trovecap world-entry` leaves out a column whose bytes match another
    /// player's name or entity id, as it did with two plaza columns of the hub capture
    /// `20261021T213338Z_hub`.
    pub(crate) fn fill_manifest(
        &mut self,
        columns: Option<&crate::world::columns::CapturedColumns>,
    ) -> (usize, usize) {
        let origin = |m: &RawMessage| {
            let int = |n| {
                m.field(n)
                    .and_then(|f| f.value.as_int())
                    .and_then(|v| i32::try_from(v).ok())
                    .unwrap_or(0)
            };
            (int(0), int(1))
        };
        let phase = &self.phases[MAP_DATA];
        let mut carried: std::collections::HashSet<(i32, i32)> = phase
            .iter()
            .map(|c| &c.message)
            .filter(|m| m.type_id == wire::WorldMapData::TYPE_ID)
            .map(origin)
            .collect();
        let entry_owner = phase
            .iter()
            .map(|c| &c.message)
            .filter(|m| m.type_id == wire::WorldMapData::TYPE_ID)
            .find_map(|m| m.field(4).cloned());
        let listed: Vec<(i32, i32)> = phase
            .iter()
            .filter_map(|c| wire::MapdataColumnManifest::from_raw(&c.message).ok())
            .flat_map(|manifest| {
                manifest
                    .columns
                    .iter()
                    .map(|c| (c.x.unwrap_or(0), c.z.unwrap_or(0)))
                    .collect::<Vec<_>>()
            })
            .collect();
        let (mut added, mut missing) = (0, 0);
        for wanted in listed {
            if carried.contains(&wanted) {
                continue;
            }
            match columns.and_then(|c| c.message_at(wanted)) {
                Some(message) => {
                    let mut message = message.clone();
                    if let Some(field) = entry_owner.as_ref().filter(|_| message.field(4).is_none())
                    {
                        message.fields.push(field.clone());
                        message.fields.sort_by_key(|f| f.num);
                    }
                    self.phases[MAP_DATA].push(Captured {
                        message,
                        subst: Vec::new(),
                    });
                    carried.insert(wanted);
                    added += 1;
                }
                None => missing += 1,
            }
        }
        (added, missing)
    }

    /// Whether the file is a shared entry without the own entity (`troveps-world-entry/2`), which a
    /// profile template completes ([`super::AssembledEntryContent`]).
    #[must_use]
    pub fn is_shared(&self) -> bool {
        self.summary.own_entity_from_template
    }

    /// The entity id the capture gave the player (the meta record's `own_entity`).
    #[must_use]
    pub fn own_entity(&self) -> u64 {
        self.own_entity
    }

    /// The messages after `WORLD_READY` for `entry`, with `own_entity` as field 2 of the own
    /// `WORLD_LOCAL_PLAYER_LOADED` of a `/2` file (a `/1` file's are sent as they are).
    pub(super) fn player_loaded_with(
        &self,
        entry: &EntryContext,
        own_entity: Vec<u8>,
    ) -> Vec<RawMessage> {
        let mut messages = self.render(PLAYER_LOADED, entry);
        if let Some(message) = self.own_line.and_then(|at| messages.get_mut(at)) {
            let at = message
                .fields
                .iter()
                .position(|field| field.num > OWN_ENTITY_FIELD)
                .unwrap_or(message.fields.len());
            message
                .fields
                .insert(at, RawField::bytes(OWN_ENTITY_FIELD, own_entity));
        }
        messages
    }

    /// What the file holds, by counts.
    #[must_use]
    pub fn summary(&self) -> &CapturedSummary {
        &self.summary
    }

    /// The highest entity id at a place the file names. troved's own entity ids for players
    /// should start above it, so that no other player shares an id with a captured entity.
    #[must_use]
    pub fn max_entity_id(&self) -> u64 {
        self.entities.iter().copied().max().unwrap_or(0)
    }

    /// The messages of `phase` for `entry`, with its values filled in.
    fn render(&self, phase: usize, entry: &EntryContext) -> Vec<RawMessage> {
        let ids = Ids {
            captured_own: self.own_entity,
            own: entry.entity_id,
            swap: self.entities.contains(&entry.entity_id),
            world: entry.wire_world_id,
            account: entry.glyph_account_id,
        };
        self.phases[phase]
            .iter()
            .map(|captured| {
                let mut message = captured.message.clone();
                // Offsets count in the captured bytes, and a new header id may be shorter or
                // longer than the captured one: headers go last.
                let (headers, others): (Vec<Subst>, Vec<Subst>) = captured
                    .subst
                    .iter()
                    .partition(|s| matches!(s, Subst::EntityHeader(_)));
                for s in others.into_iter().chain(headers) {
                    ids.fill(&mut message, s);
                }
                message
            })
            .collect()
    }
}

impl WorldEntryContent for CapturedEntryContent {
    fn map_data(&self, entry: &EntryContext) -> Vec<RawMessage> {
        let mut messages = self.render(MAP_DATA, entry);
        if !messages
            .iter()
            .any(|m| m.type_id == wire::WorldMapData::TYPE_ID)
        {
            messages.push(RawMessage::empty(wire::WorldMapData::TYPE_ID));
        }
        messages
    }

    fn world_data(&self, entry: &EntryContext) -> Vec<RawMessage> {
        self.render(WORLD_DATA, entry)
    }

    fn player_loaded(&self, entry: &EntryContext) -> Vec<RawMessage> {
        self.render(PLAYER_LOADED, entry)
    }

    fn highest_entity_id(&self) -> u64 {
        self.max_entity_id()
    }

    fn map_columns(&self) -> Vec<RawMessage> {
        // A column's fields are its position and its terrain: nothing to fill in.
        self.phases[MAP_DATA]
            .iter()
            .filter(|c| c.subst.is_empty())
            .map(|c| &c.message)
            .filter(|m| m.type_id == wire::WorldMapData::TYPE_ID && m.field(2).is_some())
            .cloned()
            .collect()
    }

    fn player_health(&self) -> Option<f64> {
        let loaded = self.phases[PLAYER_LOADED].iter().find(|c| {
            c.message.type_id == wire::WorldLocalPlayerLoaded::TYPE_ID
                && protocol::parse_local_player_loaded(&c.message) == Some(self.own_entity)
        })?;
        entity_health(loaded.message.field(2)?.value.as_bytes()?)
    }
}

/// The health component of an entity: field 22 is its health (`f64`).
pub(super) const HEALTH_COMPONENT: u64 = 0x02;

/// f22 of a body of the health component [`HEALTH_COMPONENT`], when it is finite and positive.
pub(super) fn component_health(body: &[u8]) -> Option<f64> {
    const HEALTH_FIELD: u64 = 22;
    let document = trove_content::binfab::parse_sections(body);
    let health = document
        .sections
        .iter()
        .find_map(|section| section.get(HEALTH_FIELD)?.as_f64())?;
    (health.is_finite() && health > 0.0).then_some(health)
}

/// f22 of the health component 0x02 of an entity blob `[kind][zigzag id][uleb length][components]`,
/// each component `[uleb type][uleb length][body]` (s1-gameplay-messages section 12.2), when it is
/// finite and positive.
fn entity_health(blob: &[u8]) -> Option<f64> {
    let (_, _, rest) = header_parts(blob)?;
    let mut reader = Reader::new(rest);
    let length = usize::try_from(reader.read_varint().ok()?).ok()?;
    let mut components = reader.rest().get(..length)?;
    while !components.is_empty() {
        let mut reader = Reader::new(components);
        let kind = reader.read_varint().ok()?;
        let range = reader.read_length_delimited().ok()?;
        if kind == HEALTH_COMPONENT {
            return component_health(components.get(range)?);
        }
        components = components.get(range.end..)?;
    }
    None
}

/// The values of one entry.
struct Ids {
    captured_own: u64,
    own: u64,
    /// The entry's own id is one the capture gave another entity: that one gets `captured_own`.
    swap: bool,
    world: i64,
    account: u64,
}

impl Ids {
    fn entity(&self, id: u64) -> u64 {
        if id == self.captured_own {
            self.own
        } else if self.swap && id == self.own {
            self.captured_own
        } else {
            id
        }
    }

    /// Fills in one field. [`CapturedEntryContent::load`] checked that the field is there and of
    /// the right wire, so a mismatch leaves the message as captured.
    fn fill(&self, message: &mut RawMessage, subst: Subst) {
        let num = match subst {
            Subst::Entity(num)
            | Subst::EntityHeader(num)
            | Subst::EntityFixed64(num, _)
            | Subst::World(num)
            | Subst::WorldFixed64(num, _)
            | Subst::Account(num) => num,
        };
        let Some(field) = message.fields.iter_mut().find(|f| f.num == num) else {
            return;
        };
        let value = match (subst, &field.value) {
            (Subst::Entity(_), value) => value
                .as_int()
                .and_then(|id| u64::try_from(id).ok())
                .and_then(|id| same_wire(value, i128::from(self.entity(id)))),
            (Subst::World(_), _) => RawValue::from_int(i128::from(self.world)),
            (Subst::Account(_), value) => same_wire(value, i128::from(self.account)),
            (Subst::EntityHeader(_), RawValue::Bytes(bytes)) => {
                header_parts(bytes).map(|(kind, id, rest)| {
                    let mut out = Vec::with_capacity(bytes.len() + 2);
                    out.push(kind);
                    put_varint(&mut out, zigzag_encode(self.entity(id) as i64));
                    out.extend_from_slice(rest);
                    RawValue::Bytes(Bytes::from(out))
                })
            }
            (Subst::EntityFixed64(_, at), RawValue::Bytes(bytes)) => {
                fixed64(bytes, at).map(|id| with_fixed64(bytes, at, self.entity(id)))
            }
            (Subst::WorldFixed64(_, at), RawValue::Bytes(bytes)) => {
                fixed64(bytes, at).map(|_| with_fixed64(bytes, at, self.world as u64))
            }
            _ => None,
        };
        if let Some(value) = value {
            field.wire = value.wire();
            field.value = value;
        }
    }
}

/// `value` written as `old` was: wire 3 stays wire 3 (P1 takes its own entity id only as wire 3),
/// wire 2 stays zigzag, wires 0 and 1 follow the value.
fn same_wire(old: &RawValue, value: i128) -> Option<RawValue> {
    match old {
        RawValue::Varint(_) => u64::try_from(value).ok().map(RawValue::Varint),
        RawValue::Zigzag(_) => i64::try_from(value).ok().map(RawValue::Zigzag),
        _ => RawValue::from_int(value),
    }
}

/// The entity id the capture holds where `subst` points, checking the field is there and fits.
fn captured_entity(message: &RawMessage, subst: Subst) -> Result<Option<u64>, &'static str> {
    let (Subst::Entity(num)
    | Subst::EntityHeader(num)
    | Subst::EntityFixed64(num, _)
    | Subst::World(num)
    | Subst::WorldFixed64(num, _)
    | Subst::Account(num)) = subst;
    let value = &message.field(num).ok_or("no such field")?.value;
    match subst {
        Subst::Entity(_) => value
            .as_int()
            .and_then(|id| u64::try_from(id).ok())
            .map(Some)
            .ok_or("not an entity id"),
        Subst::World(_) | Subst::Account(_) => value.as_int().map(|_| None).ok_or("not an integer"),
        Subst::EntityHeader(_) => value
            .as_bytes()
            .and_then(|b| header_parts(b))
            .map(|(_, id, _)| Some(id))
            .ok_or("no entity header"),
        Subst::EntityFixed64(_, at) => value
            .as_bytes()
            .and_then(|b| fixed64(b, at))
            .map(Some)
            .ok_or("no eight bytes at the offset"),
        Subst::WorldFixed64(_, at) => value
            .as_bytes()
            .and_then(|b| fixed64(b, at))
            .map(|_| None)
            .ok_or("no eight bytes at the offset"),
    }
}

/// An entity blob's kind byte, entity id and the bytes after the id.
fn header_parts(bytes: &[u8]) -> Option<(u8, u64, &[u8])> {
    let (&kind, rest) = bytes.split_first()?;
    let mut reader = Reader::new(rest);
    let id = u64::try_from(reader.read_zigzag().ok()?).ok()?;
    Some((kind, id, reader.rest()))
}

fn fixed64(bytes: &[u8], at: usize) -> Option<u64> {
    let eight: [u8; 8] = bytes.get(at..at.checked_add(8)?)?.try_into().ok()?;
    Some(u64::from_le_bytes(eight))
}

fn with_fixed64(bytes: &Bytes, at: usize, value: u64) -> RawValue {
    let mut out = bytes.to_vec();
    out[at..at + 8].copy_from_slice(&value.to_le_bytes());
    RawValue::Bytes(Bytes::from(out))
}

pub(crate) fn parse_line<'a, T: Deserialize<'a>>(line: &'a str, what: &str) -> Result<T, String> {
    serde_json::from_str(line).map_err(|e| format!("not a {what} record ({})", json_problem(&e)))
}

/// A JSON error by category and column only (serde's messages can quote the input).
pub(crate) fn json_problem(error: &serde_json::Error) -> String {
    let what = match error.classify() {
        serde_json::error::Category::Io => "read error",
        serde_json::error::Category::Syntax => "invalid JSON",
        serde_json::error::Category::Data => "unexpected keys or values",
        serde_json::error::Category::Eof => "truncated JSON",
    };
    format!("{what} at column {}", error.column())
}

/// Standard base64 with padding, as trovecap writes it.
pub(crate) fn decode_base64(text: &str) -> Option<Vec<u8>> {
    fn sextet(c: u8) -> Option<u32> {
        Some(u32::from(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        }))
    }
    let text = text.as_bytes();
    if !text.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    for (i, chunk) in text.chunks(4).enumerate() {
        let last = (i + 1) * 4 == text.len();
        let pad = chunk.iter().rev().take_while(|c| **c == b'=').count();
        if pad > 2 || (pad > 0 && !last) {
            return None;
        }
        let mut word = 0u32;
        for c in &chunk[..4 - pad] {
            word = word << 6 | sextet(*c)?;
        }
        word <<= 6 * pad as u32;
        let bytes = word.to_be_bytes();
        out.extend_from_slice(&bytes[1..4 - pad]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use trove_store::WorldKind;

    use super::*;

    const OWN: u64 = 424_242;
    const WORLD: i64 = -81_000;

    const GLYPH: u64 = 900_000_000_000_077;

    fn entry(entity_id: u64) -> EntryContext {
        EntryContext::new(3, "hub", WorldKind::Hub, 7, GLYPH, entity_id, [0, 32, 0])
    }

    fn b64(bytes: &[u8]) -> String {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let mut word = [0u8; 3];
            word[..chunk.len()].copy_from_slice(chunk);
            let n = u32::from(word[0]) << 16 | u32::from(word[1]) << 8 | u32::from(word[2]);
            for i in 0..4 {
                if i <= chunk.len() {
                    out.push(char::from(ALPHABET[(n >> (18 - 6 * i) & 63) as usize]));
                } else {
                    out.push('=');
                }
            }
        }
        out
    }

    /// An entity blob: kind byte, zigzag id, then `rest`.
    fn blob(kind: u8, id: u64, rest: &[u8]) -> Vec<u8> {
        let mut out = vec![kind];
        put_varint(&mut out, zigzag_encode(id as i64));
        out.extend_from_slice(rest);
        out
    }

    fn line(phase: &str, message: &RawMessage, subst: &str) -> String {
        format!(
            r#"{{"type":"message","seq":0,"phase":"{phase}","at_ms":1,"type_id":"0x{:08X}","bytes":"{}","subst":[{subst}]}}"#,
            message.type_id,
            b64(&message.encode().unwrap())
        )
    }

    /// A small entry in the file format: a map column, the world object, a service with id 1, a
    /// permission message with an account id, and the own entity.
    fn sample() -> Vec<String> {
        let column = RawMessage {
            type_id: wire::WorldMapData::TYPE_ID,
            fields: vec![
                RawField::uint(0, 16),
                RawField::bytes(2, vec![0x78, 0x01, 0x03, 0x00]),
            ],
        };
        let mut object = vec![0x04];
        object.extend(WORLD.to_le_bytes());
        object.extend(b"\x04$Hub");
        let data = RawMessage {
            type_id: wire::WorldData::TYPE_ID,
            fields: vec![RawField::int(0, WORLD), RawField::bytes(1, object)],
        };
        let service = RawMessage {
            type_id: wire::WorldServiceState::TYPE_ID,
            fields: vec![
                RawField::uint(0, 1),
                RawField::bytes(1, blob(0x36, 1, b"\x00\x1e")),
                RawField::text(2, "exampleservice"),
            ],
        };
        let permission = RawMessage {
            type_id: wire::WorldPermissionState::TYPE_ID,
            fields: vec![RawField::uint(0, 10_000_001), RawField::uint(1, 3)],
        };
        let mut own = blob(0x00, OWN, b"\x10");
        own.extend(OWN.to_le_bytes());
        own.extend(b"xxxx\x1e");
        let loaded = RawMessage {
            type_id: wire::WorldLocalPlayerLoaded::TYPE_ID,
            fields: vec![RawField::uint(0, OWN), RawField::bytes(2, own)],
        };
        vec![
            format!(
                r#"{{"type":"meta","format":"{FORMAT}","own_entity":{OWN},"complete":false,"missing":[{{"type_id":"0x0744D098","count":64,"bytes":1}}]}}"#
            ),
            line("map_data", &column, ""),
            line(
                "world_data",
                &data,
                r#"{"field":0,"kind":"world"},{"field":1,"kind":"world_fixed64","at":1}"#,
            ),
            line(
                "player_loaded",
                &service,
                r#"{"field":0,"kind":"entity"},{"field":1,"kind":"entity_header"}"#,
            ),
            line(
                "player_loaded",
                &permission,
                r#"{"field":0,"kind":"account"}"#,
            ),
            line(
                "player_loaded",
                &loaded,
                r#"{"field":0,"kind":"entity"},{"field":2,"kind":"entity_header"},{"field":2,"kind":"entity_fixed64","at":5}"#,
            ),
            r#"{"type":"end","messages":5,"bytes":0}"#.to_owned(),
        ]
    }

    fn write(lines: &[String]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("entry.jsonl");
        let mut file = File::create(&path).unwrap();
        for line in lines {
            writeln!(file, "{line}").unwrap();
        }
        (dir, path)
    }

    fn load(lines: &[String]) -> Result<CapturedEntryContent, CapturedError> {
        let (_dir, path) = write(lines);
        CapturedEntryContent::load(&path)
    }

    #[test]
    fn columns_the_manifest_lists_but_the_entry_lacks_come_from_the_captured_columns() {
        use crate::world::columns::CapturedColumns;
        use trove_content::kiwi;
        // The entry: a manifest of (16, 0), (32, 0) and (48, 0), and the column at (16, 0) only,
        // owned by 1 (field 4).
        let reference = |x| wire::MapdataColumnRef {
            x: Some(x),
            unknown_1: None,
            z: None,
            unknown_fields: Vec::new(),
        };
        let manifest = wire::MapdataColumnManifest {
            columns: vec![reference(16), reference(32), reference(48)],
            unknown_fields: Vec::new(),
        }
        .to_raw();
        let column = RawMessage {
            type_id: wire::WorldMapData::TYPE_ID,
            fields: vec![
                RawField::uint(0, 16),
                RawField::bytes(2, vec![0x78, 0x01, 0x03, 0x00]),
                RawField::uint(4, 1),
            ],
        };
        let mut lines = sample();
        lines[1] = line("map_data", &column, "");
        lines.insert(1, line("map_data", &manifest, ""));
        *lines.last_mut().unwrap() = r#"{"type":"end","messages":6,"bytes":0}"#.to_owned();
        // Without captured columns the listed (32, 0) and (48, 0) stay missing.
        let mut content = load(&lines).unwrap();
        assert_eq!(content.fill_manifest(None), (0, 2));
        // The captured columns have them: they join the entry's map data, (32, 0) of an older
        // file without an owner taking the entry's, (48, 0) keeping its own owner, 9 with field 5.
        let synthetic = crate::world::columns::tests::synthetic_column(40, 0);
        let blob = bytes::Bytes::from(kiwi::deflate_column(&synthetic.encode().unwrap()).unwrap());
        let captured_column = crate::protocol::map_column(32, 0, blob.clone(), None, false);
        let mut owned = crate::protocol::map_column(48, 0, blob, None, false);
        owned.fields.push(RawField::uint(4, 9));
        owned.fields.push(RawField::uint(5, 1));
        let (_dir, path) = write(&[
            r#"{"type":"meta","format":"troveps-map-columns/1"}"#.to_owned(),
            format!(
                r#"{{"type":"column","x":32,"z":0,"bytes":"{}"}}"#,
                b64(&captured_column.encode().unwrap())
            ),
            format!(
                r#"{{"type":"column","x":48,"z":0,"bytes":"{}"}}"#,
                b64(&owned.encode().unwrap())
            ),
            r#"{"type":"end","columns":2,"bytes":0}"#.to_owned(),
        ]);
        let columns = CapturedColumns::load(&path).unwrap();
        assert_eq!(content.fill_manifest(Some(&columns)), (2, 0));
        let map = content.map_columns();
        let origins: Vec<(Option<i128>, Option<i128>)> = map
            .iter()
            .map(|m| {
                (
                    m.field(0).and_then(|f| f.value.as_int()),
                    m.field(4).and_then(|f| f.value.as_int()),
                )
            })
            .collect();
        assert_eq!(
            origins,
            [
                (Some(16), Some(1)),
                (Some(32), Some(1)),
                (Some(48), Some(9))
            ]
        );
        assert_eq!(map[2], owned, "as the file holds it");
        // A second fill adds nothing.
        assert_eq!(content.fill_manifest(Some(&columns)), (0, 0));
    }

    #[test]
    fn base64_as_trovecap_writes_it() {
        for len in 0..10 {
            let bytes: Vec<u8> = (0..len).map(|i| (i * 37 + 200) as u8).collect();
            assert_eq!(decode_base64(&b64(&bytes)).unwrap(), bytes);
        }
        assert_eq!(decode_base64("AA=A"), None);
        assert_eq!(decode_base64("AAA"), None);
        assert_eq!(decode_base64("A*AA"), None);
    }

    #[test]
    fn entries_get_their_own_ids_and_the_world_id() {
        let content = load(&sample()).unwrap();
        let summary = content.summary();
        assert_eq!(
            (summary.map_data, summary.world_data, summary.player_loaded),
            (1, 1, 3)
        );
        assert_eq!(summary.dropped, 64);
        assert!(!summary.complete);
        assert_eq!(content.max_entity_id(), OWN);
        assert_eq!(content.highest_entity_id(), OWN);

        // Entity 500 collides with nothing.
        let entry = entry(500);
        let world = protocol::wire_world_id(3);
        let data = &content.world_data(&entry)[0];
        assert_eq!(data.field(0).unwrap().value, RawValue::Zigzag(world));
        let object = data.field(1).unwrap().value.as_bytes().unwrap();
        assert_eq!(fixed64(object, 1), Some(world as u64));
        assert_eq!(&object[9..], b"\x04$Hub");

        let loaded = content.player_loaded(&entry);
        let types: Vec<u32> = loaded.iter().map(|m| m.type_id).collect();
        assert_eq!(
            types,
            [
                wire::WorldServiceState::TYPE_ID,
                wire::WorldPermissionState::TYPE_ID,
                wire::WorldLocalPlayerLoaded::TYPE_ID
            ]
        );
        // The permission message names the player's own Glyph account, in the captured wire.
        let account = loaded[1].field(0).unwrap();
        assert_eq!(account.value, RawValue::Varint(GLYPH));
        assert_eq!(loaded[1].field(1).unwrap().value.as_int(), Some(3));
        assert_eq!(protocol::parse_local_player_loaded(&loaded[2]), Some(500));
        assert_eq!(loaded[2].field(0).unwrap().wire, 3);
        let own = loaded[2].field(2).unwrap().value.as_bytes().unwrap();
        let (kind, id, rest) = header_parts(own).unwrap();
        assert_eq!((kind, id), (0x00, 500));
        assert_eq!(fixed64(rest, 1), Some(500));
        assert!(rest.ends_with(b"xxxx\x1e"));
        // Like the official encoders, the capture writes the id 1 as wire 1.
        assert_eq!(loaded[0].field(0).unwrap().value, RawValue::One);

        let map = content.map_data(&entry);
        assert_eq!(map.len(), 1);
        assert_eq!(map[0].type_id, wire::WorldMapData::TYPE_ID);
        assert_eq!(content.map_columns(), map, "the column, as captured");
    }

    #[test]
    fn a_colliding_entity_takes_the_captured_own_id() {
        let content = load(&sample()).unwrap();
        // troved's first player is entity 1, which the capture gave a service.
        let loaded = content.player_loaded(&entry(1));
        let service = &loaded[0];
        assert_eq!(service.field(0).unwrap().value, RawValue::Varint(OWN));
        let blob = service.field(1).unwrap().value.as_bytes().unwrap();
        assert_eq!(header_parts(blob).unwrap().1, OWN);
        assert_eq!(protocol::parse_local_player_loaded(&loaded[2]), Some(1));
        let own = loaded[2].field(2).unwrap().value.as_bytes().unwrap();
        assert_eq!(header_parts(own).unwrap().1, 1);
    }

    #[test]
    fn map_data_without_columns_gets_the_minimal_one() {
        let mut lines = sample();
        lines.remove(1);
        *lines.last_mut().unwrap() = r#"{"type":"end","messages":4}"#.to_owned();
        let content = load(&lines).unwrap();
        let map = content.map_data(&entry(5));
        assert_eq!(map, [RawMessage::empty(wire::WorldMapData::TYPE_ID)]);
        assert!(content.map_columns().is_empty());
    }

    #[test]
    fn unusable_files_are_refused_by_position() {
        let refused = |lines: Vec<String>, expected: &str| {
            let error = load(&lines).unwrap_err().to_string();
            assert!(error.contains(expected), "{error}");
            // Nothing of the content shows: no base64, no names.
            assert!(
                !error.contains("$Hub") && !error.contains("exampleservice"),
                "{error}"
            );
        };
        let mut lines = sample();
        lines.pop();
        refused(lines, "no end record");

        let mut lines = sample();
        lines[0] = lines[0].replace(FORMAT, "troveps-world-entry/9");
        refused(
            lines,
            "not a troveps-world-entry/1 or troveps-world-entry/2 file",
        );

        let mut lines = sample();
        lines[2] = lines[2].replace("0x019F2382", "0x019F2383");
        refused(lines, "line 3: the message is of type 0x019F2382");

        let mut lines = sample();
        lines[2] = lines[2].replace(r#""field":0,"kind":"world""#, r#""field":5,"kind":"world""#);
        refused(lines, "line 3: message 0x019F2382: field 5: no such field");

        let mut lines = sample();
        lines[5] = lines[5].replace(r#""at":5"#, r#""at":40"#);
        refused(lines, "field 2: no eight bytes at the offset");

        let mut lines = sample();
        lines[4] = lines[4].replace(
            r#""field":0,"kind":"account""#,
            r#""field":9,"kind":"account""#,
        );
        refused(lines, "line 5: message 0x096A13A9: field 9: no such field");

        let mut lines = sample();
        lines.remove(2);
        *lines.last_mut().unwrap() = r#"{"type":"end","messages":4}"#.to_owned();
        refused(lines, "no WORLD_DATA");

        let mut lines = sample();
        lines.remove(5);
        *lines.last_mut().unwrap() = r#"{"type":"end","messages":4}"#.to_owned();
        refused(lines, "no WORLD_LOCAL_PLAYER_LOADED of the own entity");

        // A varint written longer than it needs does not re-encode to its own bytes.
        let mut lines = sample();
        let data = RawMessage {
            type_id: wire::WorldData::TYPE_ID,
            fields: vec![RawField::int(0, WORLD)],
        };
        let mut bytes = data.encode().unwrap();
        let tag = bytes.len() - 5;
        bytes.splice(tag + 1..tag + 4, [0xcf, 0xf0, 0x89, 0x00]);
        let total = (bytes.len() - 4) as u32;
        bytes[..4].copy_from_slice(&total.to_le_bytes());
        lines[2] = format!(
            r#"{{"type":"message","phase":"world_data","type_id":"0x019F2382","bytes":"{}"}}"#,
            b64(&bytes)
        );
        refused(lines, "does not re-encode to its own bytes");

        // A message of more tiny fields than a message may hold, and messages that hold too many
        // together: refused before they cost memory.
        let tiny = |count: usize| RawMessage {
            type_id: wire::WorldEntityUpdate::TYPE_ID,
            fields: vec![RawField::uint(1, 1); count],
        };
        let mut lines = sample();
        lines.insert(
            3,
            line("world_data", &tiny(MESSAGE_LIMITS.max_fields + 1), ""),
        );
        *lines.last_mut().unwrap() = r#"{"type":"end","messages":6}"#.to_owned();
        refused(lines, "line 4: the message does not parse");

        let mut lines = sample();
        let many = MAX_FIELDS / MESSAGE_LIMITS.max_fields + 1;
        for _ in 0..many {
            lines.insert(3, line("world_data", &tiny(MESSAGE_LIMITS.max_fields), ""));
        }
        *lines.last_mut().unwrap() = format!(r#"{{"type":"end","messages":{}}}"#, 5 + many);
        // The column and WORLD_DATA come first, so the 16th of them goes over.
        refused(
            lines,
            &format!(
                "line {}: the messages up to here hold more than",
                3 + many - 1
            ),
        );
    }
}
