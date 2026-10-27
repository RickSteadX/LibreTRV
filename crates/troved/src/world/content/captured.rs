//! A world entry as the official server sent it ([`CapturedEntryContent`]), read from the file
//! `trovecap world-entry` cut it into: with the own entity (format `troveps-world-entry/1`), which
//! troved does not serve, or without it (`/2`), which [`super::HubEntry`] holds as troved's model
//! of the hub entry.

use std::collections::HashSet;
use std::fmt;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

use bytes::Bytes;
use serde::Deserialize;
use trove_codec::typed::Message;
use trove_codec::wire::{Reader, put_varint, zigzag_encode};
use trove_codec::{ParseLimits, RawMessage, RawValue};

use super::{EntryContext, wire};

/// The format name in the `meta` record of an entry with the captured own entity.
pub const FORMAT: &str = "troveps-world-entry/1";

/// The format name in the `meta` record of a shared entry: the `/1` messages with field 2 of the
/// own `WORLD_LOCAL_PLAYER_LOADED` taken out, that line marked with what fills it, and the meta
/// record naming the same ([`OWN_ENTITY_BUILT`]). `trovecap world-entry --without-own-entity`
/// writes one for troved's builder (crates/trove-tools/src/worldentry.rs). The older form that
/// `trovecap profile-template` wrote until docs/refactor.md step 3.3 (`own_entity_source`
/// `"profile-template"`, the line marked `"template"`) is refused since step 4.3.
pub const SHARED_FORMAT: &str = "troveps-world-entry/2";

/// What fills the own `WORLD_LOCAL_PLAYER_LOADED` of a [`SHARED_FORMAT`] file, both as the meta
/// record's `own_entity_source` and as the own-entity line's `own_entity` marking: troved builds
/// each player's own entity ([`super::HubEntry`]).
const OWN_ENTITY_BUILT: &str = "built";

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
    /// Whether the file is a shared entry without the own entity (`troveps-world-entry/2`) whose
    /// own entity troved builds (`trovecap world-entry --without-own-entity`).
    pub own_entity_built: bool,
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
        if self.own_entity_built {
            f.write_str(", own entity built by troved")?;
        }
        Ok(())
    }
}

/// A field troved fills in, by field number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Subst {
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
#[derive(Clone)]
pub(super) struct Captured {
    pub(super) message: RawMessage,
    pub(super) subst: Vec<Subst>,
}

impl Captured {
    /// The message for the entry `ids` describes, with its values filled in.
    pub(super) fn render(&self, ids: &Ids) -> RawMessage {
        let mut message = self.message.clone();
        for s in fill_order(&self.subst) {
            ids.fill(&mut message, s);
        }
        message
    }
}

/// `subst` in the order troved fills them in: offsets count in the captured bytes, and a new
/// header id may be shorter or longer than the captured one, so headers go last.
pub(super) fn fill_order(subst: &[Subst]) -> impl Iterator<Item = Subst> + '_ {
    let header = |s: &Subst| matches!(s, Subst::EntityHeader(_));
    let others = subst.iter().filter(move |s| !header(s));
    others
        .chain(subst.iter().filter(move |s| header(s)))
        .copied()
}

/// The phases of an entry, in the order troved sends them ([`super::HubEntry`]): the map data,
/// the world data at the channel join, and the messages after `WORLD_READY`.
pub(super) const MAP_DATA: usize = 0;
pub(super) const WORLD_DATA: usize = 1;
pub(super) const PLAYER_LOADED: usize = 2;

/// A world entry as the official server sent it, and the fields troved fills in per entry.
///
/// `trovecap world-entry` cuts the server's messages of one world entry out of a redacted capture
/// into a content file (format `troveps-world-entry/1`, documented in
/// crates/trove-tools/src/worldentry.rs): each message byte for byte, the phase troved sends it
/// in, and the fields that differ per session. [`CapturedEntryContent::load`] reads such a file
/// once; every entry then gets copies with these fields filled in ([`super::HubEntry`]):
///
/// - **Entity ids.** The capture's own entity id becomes the entry's. Should the entry's id be one
///   the capture gave another entity (troved counts players from 1, the capture's services use 1
///   to 42), that entity gets the capture's own id instead, so no two entities share an id at the
///   places the file names: integer fields, entity headers and the eight-byte copies inside the
///   own entity. Ids the capture holds elsewhere stay as they are; troved's other players should
///   get ids above [`CapturedEntryContent::max_entity_id`].
/// - **The world id**, as troved puts it on the wire ([`EntryContext::wire_world_id`]).
/// - **Account ids** (`WORLD_PERMISSION_STATE` field 0) become the social id troved gives the
///   player's own entity (its local account id, type 0 section 1 field 3). The client XORs each
///   access level of that message with field 0 and again with that social id, and opens the
///   marketplace, trading and club and community chests at 1 to 3 (FACT, `FUN_1404ec930`,
///   `FUN_140935800`, `FUN_140935760`); the official server sent the same id in both (OBSERVED,
///   the two newest goldens, 8 of 8, every level open). The Glyph account id there left them
///   closed.
///
/// A `/1` file holds the owner's whole profile (`WORLD_LOCAL_PLAYER_LOADED` field 2), and troved
/// refuses to serve it. A `/2` file (`troveps-world-entry/2`, `trovecap world-entry
/// --without-own-entity`) is the same entry without it: its own `WORLD_LOCAL_PLAYER_LOADED` lacks
/// field 2, which troved builds per player ([`super::HubEntry`]). troved only reads either;
/// `Debug`, [`CapturedSummary`] and every error describe it by counts, line numbers and type ids,
/// never by content.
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

/// What [`CapturedEntryContent::fill_manifest`] did for the columns the entry's column manifest
/// lists and its map data lacks, by counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ManifestFill {
    /// Taken from the captured map columns.
    pub(crate) added: usize,
    /// Stubbed, for the hub's model to generate.
    pub(crate) stubbed: usize,
    /// Still missing: the client waits for them at "Entering World".
    pub(crate) missing: usize,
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
    /// On the own-entity line of a `/2` file: `"built"` ([`OWN_ENTITY_BUILT`]).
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
    /// Reads a content file written by `trovecap world-entry` (`/1`, or `/2` with
    /// `--without-own-entity`).
    ///
    /// # Errors
    ///
    /// [`CapturedError::Io`] when the file cannot be read; [`CapturedError::Format`] when it is
    /// not a complete `troveps-world-entry/1` or `/2` file, is larger than 16 MiB, a message does
    /// not parse within 4096 fields and 8 levels or re-encode to its own bytes, the messages hold
    /// more than 65,536 fields together, a substitution names a field the message does not have,
    /// the entry lacks `WORLD_DATA` or the own `WORLD_LOCAL_PLAYER_LOADED`, or (in a `/2` file)
    /// the meta record does not name `"built"` as the own entity's source, or the own-entity line
    /// is not marked `"built"`, marked twice, or still holds field 2.
    pub fn load(path: &Path) -> Result<Self, CapturedError> {
        let io = |source| CapturedError::Io {
            path: path.to_path_buf(),
            source,
        };
        let file = File::open(path).map_err(io)?;
        let size = file.metadata().map_err(io)?.len();
        if size > MAX_FILE {
            return Err(CapturedError::Format {
                path: path.to_path_buf(),
                reason: format!("larger than {} MiB", MAX_FILE >> 20),
            });
        }
        Self::read(BufReader::new(file.take(MAX_FILE)), path)
    }

    /// Reads the records of a content file from `reader`, as [`CapturedEntryContent::load`] reads
    /// them from the file at `path`, which names it in errors (for an entry written in memory,
    /// [`super::HubEntry::synthetic`]).
    ///
    /// # Errors
    ///
    /// As [`CapturedEntryContent::load`].
    pub(super) fn read(reader: impl BufRead, path: &Path) -> Result<Self, CapturedError> {
        let io = |source| CapturedError::Io {
            path: path.to_path_buf(),
            source,
        };
        let bad = |reason: String| CapturedError::Format {
            path: path.to_path_buf(),
            reason,
        };
        let mut lines = reader.lines().enumerate();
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
            SHARED_FORMAT if meta.own_entity_source.as_deref() == Some(OWN_ENTITY_BUILT) => true,
            SHARED_FORMAT => {
                return Err(bad(format!(
                    "a {SHARED_FORMAT} file whose meta record does not name {OWN_ENTITY_BUILT:?} \
                     as the own entity's source"
                )));
            }
            _ => return Err(bad(format!("not a {FORMAT} or {SHARED_FORMAT} file"))),
        };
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
                own_entity_built: shared,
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
        content.check(shared).map_err(bad)?;
        Ok(content)
    }

    /// Adds one message record of a `/2` file (`shared`) or a `/1` file.
    fn add(&mut self, record: MessageLine, shared: bool) -> Result<(), String> {
        let phase = match record.phase.as_str() {
            "map_data" => MAP_DATA,
            "world_data" => WORLD_DATA,
            "player_loaded" => PLAYER_LOADED,
            _ => return Err("unknown phase".to_owned()),
        };
        let bytes = decode_base64(&record.bytes).ok_or("the message is not valid base64")?;
        let message =
            RawMessage::parse_hinted_with(Bytes::from(bytes.clone()), &wire::HINTS, MESSAGE_LIMITS)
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

    /// Notes the own-entity line of a `/2` file (`shared`): one `WORLD_LOCAL_PLAYER_LOADED` after
    /// `WORLD_READY`, marked `"built"`, without field 2 and without substitutions in it.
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
        if marking != OWN_ENTITY_BUILT {
            return Err(format!(
                "an own-entity marking other than {OWN_ENTITY_BUILT:?}"
            ));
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

    /// The entry needs `WORLD_DATA` at the join and the own `WORLD_LOCAL_PLAYER_LOADED`, which a
    /// `/2` file (`shared`) marks.
    fn check(&self, shared: bool) -> Result<(), String> {
        if !self.phases[WORLD_DATA]
            .iter()
            .any(|c| c.message.type_id == wire::WorldData::TYPE_ID)
        {
            return Err("no WORLD_DATA before WORLD_READY".to_owned());
        }
        let own_line = |c: &Captured| {
            c.subst.contains(&Subst::Entity(0))
                && loaded_entity(&c.message) == Some(self.own_entity)
        };
        if !self.phases[PLAYER_LOADED].iter().any(own_line) {
            return Err(
                "no WORLD_LOCAL_PLAYER_LOADED of the own entity after WORLD_READY".to_owned(),
            );
        }
        let marked = self
            .own_line
            .and_then(|at| self.phases[PLAYER_LOADED].get(at));
        if shared && !marked.is_some_and(own_line) {
            return Err(format!(
                "no own-entity line marked {OWN_ENTITY_BUILT:?} for the own entity's \
                 WORLD_LOCAL_PLAYER_LOADED"
            ));
        }
        Ok(())
    }

    /// Adds to the map-data phase every column the entry's column manifest
    /// (`MAPDATA_COLUMN_MANIFEST`) lists but the phase does not carry, from `columns` (the captured
    /// map columns), as the file holds it, its owner (fields 4 and 5,
    /// docs/research/protocol-map/mining.md section 2.3) included. A column of a file written
    /// before `trovecap map-columns` kept owners has no field 4 and gets the one the phase's own
    /// columns carry, as the entry sent it. With `stub` (generated ground behind the hub's plaza,
    /// `crate::world::columns`), a listed column no source holds gets a stub
    /// (`crate::world::columns::map_stub`), `WORLD_MAP_DATA {0: x, 1: z}` without a column, which
    /// the hub's model fills with generated ground; without, it stays missing. Says how many were
    /// added, stubbed and are still missing. The client waits for every listed column before it
    /// leaves "Entering World" (OBSERVED: with two of 64 missing it stayed at 96 %, 2026-10-22);
    /// `trovecap world-entry` leaves out a column whose bytes match another player's name or
    /// entity id, as it did with two plaza columns of the hub capture `20261021T213338Z_hub`.
    pub(crate) fn fill_manifest(
        &mut self,
        columns: Option<&crate::world::columns::CapturedColumns>,
        stub: bool,
    ) -> ManifestFill {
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
        let mut fill = ManifestFill::default();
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
                    fill.added += 1;
                }
                None if stub => {
                    self.phases[MAP_DATA].push(Captured {
                        message: crate::world::columns::map_stub(wanted.0, wanted.1),
                        subst: Vec::new(),
                    });
                    carried.insert(wanted);
                    fill.stubbed += 1;
                }
                None => fill.missing += 1,
            }
        }
        fill
    }

    /// For the private measurements of the hub's plaza (`crate::world::columns`, M9 of
    /// docs/worldgen.md): the column each spawned entity of the entry stands in
    /// (`WORLD_SPAWN_ENTITY` fields 3 and 5, its 16-block cell), `None` where it names none, and
    /// the map data's block changes as the file holds them.
    #[cfg(test)]
    pub(crate) fn spawn_columns_and_block_changes(
        &self,
    ) -> (Vec<Option<[i32; 2]>>, Vec<RawMessage>) {
        let spawns = self
            .phases
            .iter()
            .flatten()
            .filter(|c| c.message.type_id == wire::WorldSpawnEntity::TYPE_ID)
            .map(|c| {
                let spawn = wire::WorldSpawnEntity::from_raw(&c.message).ok()?;
                Some(trove_world::column_origin(spawn.cell_x?, spawn.cell_z?))
            })
            .collect();
        let changes = self.phases[MAP_DATA]
            .iter()
            .filter(|c| c.message.type_id == wire::MapdataBlockChange::TYPE_ID)
            .map(|c| c.message.clone())
            .collect();
        (spawns, changes)
    }

    /// The origins of the map data's stubs (`CapturedEntryContent::fill_manifest`), in the
    /// order sent: columns the hub's model generates.
    #[must_use]
    pub fn map_stubs(&self) -> Vec<[i32; 2]> {
        self.phases[MAP_DATA]
            .iter()
            .filter(|c| c.subst.is_empty())
            .filter_map(|c| crate::world::columns::stub_origin(&c.message))
            .collect()
    }

    /// Whether the file is a shared entry without the own entity (`troveps-world-entry/2`), which
    /// troved completes per player with its builder ([`super::HubEntry`]): a file whose meta
    /// record names `"built"` as the own entity's source.
    #[must_use]
    pub fn is_shared(&self) -> bool {
        self.summary.own_entity_built
    }

    /// The entity id the capture gave the player (the meta record's `own_entity`).
    #[must_use]
    pub fn own_entity(&self) -> u64 {
        self.own_entity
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

    /// The messages of the three phases ([`MAP_DATA`], [`WORLD_DATA`], [`PLAYER_LOADED`]) as the
    /// file holds them, with the fields to fill in.
    pub(super) fn phases(&self) -> &[Vec<Captured>; 3] {
        &self.phases
    }

    /// In a `/2` file, the position in the [`PLAYER_LOADED`] phase of the own
    /// `WORLD_LOCAL_PLAYER_LOADED`, which lacks field 2.
    pub(super) fn own_line(&self) -> Option<usize> {
        self.own_line
    }

    /// Every entity id at a place the file names, the own one included.
    pub(super) fn entities(&self) -> &HashSet<u64> {
        &self.entities
    }

    /// The map columns of the map data: its `WORLD_MAP_DATA` messages that carry a column, in
    /// the order sent. Columns carry no per-player values, so these are the messages every entry
    /// gets; the hub's model of its map is made of them (`crate::world::columns`).
    #[must_use]
    pub fn map_columns(&self) -> Vec<RawMessage> {
        // A column's fields are its position and its terrain: nothing to fill in.
        self.phases[MAP_DATA]
            .iter()
            .filter(|c| c.subst.is_empty())
            .map(|c| &c.message)
            .filter(|m| m.type_id == wire::WorldMapData::TYPE_ID && m.field(2).is_some())
            .cloned()
            .collect()
    }
}

/// The values of one entry.
pub(super) struct Ids {
    captured_own: u64,
    own: u64,
    /// The entry's own id is one the capture gave another entity: that one gets `captured_own`.
    swap: bool,
    world: i64,
    account: u64,
}

impl Ids {
    /// The values `entry` gets in an entry whose capture gave the player `captured_own` and
    /// named `entities`.
    pub(super) fn new(captured_own: u64, entities: &HashSet<u64>, entry: &EntryContext) -> Self {
        Self {
            captured_own,
            own: entry.entity_id,
            swap: entities.contains(&entry.entity_id),
            world: entry.wire_world_id,
            account: u64::try_from(entry.account_id).unwrap_or(0),
        }
    }

    /// The entry's id for the entity the capture gave `id`: the player's for the capture's own,
    /// the capture's own for one that has the player's id, every other as captured.
    pub(super) fn entity(&self, id: u64) -> u64 {
        if id == self.captured_own {
            self.own
        } else if self.swap && id == self.own {
            self.captured_own
        } else {
            id
        }
    }

    /// The world id on the wire.
    pub(super) fn world(&self) -> i64 {
        self.world
    }

    /// The player's social id, its local account id (module docs, account ids).
    pub(super) fn account(&self) -> u64 {
        self.account
    }

    /// An entity blob `[kind][zigzag id][...]` with the entry's id for its id; `bytes` when it
    /// has no such header.
    pub(super) fn header(&self, bytes: &Bytes) -> Bytes {
        let Some((kind, id, rest)) = header_parts(bytes) else {
            return bytes.clone();
        };
        let mut out = Vec::with_capacity(bytes.len() + 2);
        out.push(kind);
        put_varint(&mut out, zigzag_encode(self.entity(id) as i64));
        out.extend_from_slice(rest);
        Bytes::from(out)
    }

    /// `bytes` with the entry's id for the entity id they hold as eight little-endian bytes at
    /// `at`; `bytes` when they hold no eight bytes there.
    pub(super) fn entity_fixed64(&self, bytes: &Bytes, at: usize) -> Bytes {
        match fixed64(bytes, at) {
            Some(id) => replaced_fixed64(bytes, at, self.entity(id)),
            None => bytes.clone(),
        }
    }

    /// `bytes` with the world id as eight little-endian bytes at `at`; `bytes` when they hold no
    /// eight bytes there.
    pub(super) fn world_fixed64(&self, bytes: &Bytes, at: usize) -> Bytes {
        match fixed64(bytes, at) {
            Some(_) => replaced_fixed64(bytes, at, self.world as u64),
            None => bytes.clone(),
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
                Some(RawValue::Bytes(self.header(bytes)))
            }
            (Subst::EntityFixed64(_, at), RawValue::Bytes(bytes)) => {
                Some(RawValue::Bytes(self.entity_fixed64(bytes, at)))
            }
            (Subst::WorldFixed64(_, at), RawValue::Bytes(bytes)) => {
                Some(RawValue::Bytes(self.world_fixed64(bytes, at)))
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

/// The entity a `WORLD_LOCAL_PLAYER_LOADED` names, field 0, when the message reads as one.
fn loaded_entity(message: &RawMessage) -> Option<u64> {
    wire::WorldLocalPlayerLoaded::from_raw(message)
        .ok()
        .map(|loaded| loaded.entity_id)
}

/// `bytes` with `value` as the eight little-endian bytes at `at`, which [`fixed64`] found there.
fn replaced_fixed64(bytes: &Bytes, at: usize, value: u64) -> Bytes {
    let mut out = bytes.to_vec();
    out[at..at + 8].copy_from_slice(&value.to_le_bytes());
    Bytes::from(out)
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

/// `bytes` in standard base64 with padding, as trovecap writes them ([`decode_base64`] reads
/// them back).
pub(super) fn encode_base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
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

    use trove_codec::RawField;
    use trove_store::WorldKind;

    use super::*;
    use crate::protocol;

    const OWN: u64 = 424_242;
    const WORLD: i64 = -81_000;

    const GLYPH: u64 = 900_000_000_000_077;

    fn entry(entity_id: u64) -> EntryContext {
        EntryContext::new(3, "hub", WorldKind::Hub, 7, GLYPH, entity_id, [0, 32, 0])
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
            encode_base64(&message.encode().unwrap())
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

    /// The messages of `phase` as captured, with the values of `entry` filled in, as the hub entry
    /// sends the messages it keeps as captured (`super::super::HubEntry`).
    fn render(
        content: &CapturedEntryContent,
        phase: usize,
        entry: &EntryContext,
    ) -> Vec<RawMessage> {
        let ids = Ids::new(content.own_entity(), content.entities(), entry);
        content.phases()[phase]
            .iter()
            .map(|captured| captured.render(&ids))
            .collect()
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
        let fill = |added, stubbed, missing| ManifestFill {
            added,
            stubbed,
            missing,
        };
        let mut content = load(&lines).unwrap();
        assert_eq!(content.fill_manifest(None, false), fill(0, 0, 2));
        assert!(content.map_stubs().is_empty());
        // With generated ground they get stubs, which the hub's model fills: fields 0 and 1, the
        // 0 included, and no column.
        let mut stubbed = load(&lines).unwrap();
        assert_eq!(stubbed.fill_manifest(None, true), fill(0, 2, 0));
        assert_eq!(stubbed.map_stubs(), [[32, 0], [48, 0]]);
        assert_eq!(stubbed.map_columns().len(), 1, "a stub is no column");
        let stub = crate::world::columns::map_stub(32, 0);
        assert_eq!(
            stub.fields.iter().map(|f| f.num).collect::<Vec<_>>(),
            [0, 1]
        );
        assert_eq!(stubbed.fill_manifest(None, true), fill(0, 0, 0));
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
                encode_base64(&captured_column.encode().unwrap())
            ),
            format!(
                r#"{{"type":"column","x":48,"z":0,"bytes":"{}"}}"#,
                encode_base64(&owned.encode().unwrap())
            ),
            r#"{"type":"end","columns":2,"bytes":0}"#.to_owned(),
        ]);
        let columns = CapturedColumns::load(&path).unwrap();
        assert_eq!(content.fill_manifest(Some(&columns), false), fill(2, 0, 0));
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
        assert_eq!(content.fill_manifest(Some(&columns), true), fill(0, 0, 0));
    }

    #[test]
    fn base64_as_trovecap_writes_it() {
        for len in 0..10 {
            let bytes: Vec<u8> = (0..len).map(|i| (i * 37 + 200) as u8).collect();
            assert_eq!(decode_base64(&encode_base64(&bytes)).unwrap(), bytes);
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
        assert!(!content.is_shared());
        assert_eq!(content.max_entity_id(), OWN);

        // Entity 500 collides with nothing.
        let entry = entry(500);
        let world = protocol::wire_world_id(3);
        let data = &render(&content, WORLD_DATA, &entry)[0];
        assert_eq!(data.field(0).unwrap().value, RawValue::Zigzag(world));
        let object = data.field(1).unwrap().value.as_bytes().unwrap();
        assert_eq!(fixed64(object, 1), Some(world as u64));
        assert_eq!(&object[9..], b"\x04$Hub");

        let loaded = render(&content, PLAYER_LOADED, &entry);
        let types: Vec<u32> = loaded.iter().map(|m| m.type_id).collect();
        assert_eq!(
            types,
            [
                wire::WorldServiceState::TYPE_ID,
                wire::WorldPermissionState::TYPE_ID,
                wire::WorldLocalPlayerLoaded::TYPE_ID
            ]
        );
        // The permission message is keyed by the own entity's social id, the local account id
        // (module docs), in the captured wire.
        let account = loaded[1].field(0).unwrap();
        assert_eq!(account.value, RawValue::Varint(7));
        assert_eq!(loaded[1].field(1).unwrap().value.as_int(), Some(3));
        assert_eq!(loaded_entity(&loaded[2]), Some(500));
        assert_eq!(loaded[2].field(0).unwrap().wire, 3);
        let own = loaded[2].field(2).unwrap().value.as_bytes().unwrap();
        let (kind, id, rest) = header_parts(own).unwrap();
        assert_eq!((kind, id), (0x00, 500));
        assert_eq!(fixed64(rest, 1), Some(500));
        assert!(rest.ends_with(b"xxxx\x1e"));
        // Like the official encoders, the capture writes the id 1 as wire 1.
        assert_eq!(loaded[0].field(0).unwrap().value, RawValue::One);

        let map = render(&content, MAP_DATA, &entry);
        assert_eq!(map.len(), 1);
        assert_eq!(map[0].type_id, wire::WorldMapData::TYPE_ID);
        assert_eq!(content.map_columns(), map, "the column, as captured");
    }

    #[test]
    fn a_colliding_entity_takes_the_captured_own_id() {
        let content = load(&sample()).unwrap();
        // A player with entity id 1, which the capture gave a service.
        let loaded = render(&content, PLAYER_LOADED, &entry(1));
        let service = &loaded[0];
        assert_eq!(service.field(0).unwrap().value, RawValue::Varint(OWN));
        let blob = service.field(1).unwrap().value.as_bytes().unwrap();
        assert_eq!(header_parts(blob).unwrap().1, OWN);
        assert_eq!(loaded_entity(&loaded[2]), Some(1));
        let own = loaded[2].field(2).unwrap().value.as_bytes().unwrap();
        assert_eq!(header_parts(own).unwrap().1, 1);
    }

    /// [`sample`] as a shared entry (`troveps-world-entry/2`): the meta record names `source` as
    /// the own entity's, and the own `WORLD_LOCAL_PLAYER_LOADED` goes without field 2 and its
    /// substitutions, marked `marking`.
    fn shared_sample(source: &str, marking: &str) -> Vec<String> {
        let mut lines = sample();
        lines[0] = lines[0].replace(FORMAT, SHARED_FORMAT).replacen(
            r#""complete""#,
            &format!(r#""own_entity_source":"{source}","complete""#),
            1,
        );
        let loaded = RawMessage {
            type_id: wire::WorldLocalPlayerLoaded::TYPE_ID,
            fields: vec![RawField::uint(0, OWN)],
        };
        let own = line("player_loaded", &loaded, r#"{"field":0,"kind":"entity"}"#);
        lines[5] = format!(
            r#"{},"own_entity":"{marking}"}}"#,
            own.strip_suffix('}').unwrap()
        );
        lines
    }

    #[test]
    fn a_shared_entry_marks_its_own_line_for_the_builder() {
        // `trovecap world-entry --without-own-entity` writes "built".
        let content = load(&shared_sample("built", "built")).unwrap();
        assert!(content.is_shared());
        let summary = content.summary();
        assert!(summary.own_entity_built);
        assert!(
            summary
                .to_string()
                .ends_with(", own entity built by troved"),
            "{summary}"
        );
        assert_eq!(content.own_entity(), OWN);
        // The own line, which troved builds into, goes without field 2 and names the entry's
        // entity; the other messages are those of the /1 file.
        assert_eq!(content.own_line(), Some(2));
        let bare = render(&content, PLAYER_LOADED, &entry(500));
        assert!(bare[2].field(OWN_ENTITY_FIELD).is_none());
        assert_eq!(loaded_entity(&bare[2]), Some(500));
        let whole = load(&sample()).unwrap();
        assert_eq!(bare[..2], render(&whole, PLAYER_LOADED, &entry(500))[..2]);

        let refused = |lines: Vec<String>, expected: &str| {
            let error = load(&lines).unwrap_err().to_string();
            assert!(error.contains(expected), "{error}");
        };
        // The former `trovecap profile-template` form ("profile-template", its line marked
        // "template") went with docs/refactor.md step 4.3, and any other source or marking with it.
        refused(
            shared_sample("profile-template", "template"),
            "does not name \"built\" as the own entity's source",
        );
        refused(
            shared_sample("built", "template"),
            "line 6: an own-entity marking other than \"built\"",
        );
        refused(
            shared_sample("captured", "built"),
            "does not name \"built\" as the own entity's source",
        );
        let mut lines = shared_sample("built", "built");
        lines[0] = lines[0].replace(r#""own_entity_source":"built","#, "");
        refused(lines, "does not name \"built\"");
        // The own line must be marked, and only a /2 file marks one.
        let mut lines = shared_sample("built", "built");
        lines[5] = lines[5].replace(r#","own_entity":"built""#, "");
        refused(lines, "no own-entity line marked \"built\"");
        let mut lines = shared_sample("built", "built");
        lines[0] = lines[0].replace(SHARED_FORMAT, FORMAT);
        refused(
            lines,
            "line 6: an own-entity marking, which only a troveps-world-entry/2 file has",
        );
    }

    #[test]
    fn an_entry_without_map_data_has_no_columns() {
        // The hub entry's map data then is the empty WORLD_MAP_DATA (super::super::HubEntry).
        let mut lines = sample();
        lines.remove(1);
        *lines.last_mut().unwrap() = r#"{"type":"end","messages":4}"#.to_owned();
        let content = load(&lines).unwrap();
        assert!(content.phases()[MAP_DATA].is_empty());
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
            encode_base64(&bytes)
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
