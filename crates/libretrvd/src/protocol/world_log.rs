//! The own world history and favourites, component 0x114 (index 138, FACT), and the Homeworld
//! Heart's like.
//!
//! 0x114 holds f0, the history, a map of `WorldLogEntry` keyed by a rising number, and f1, the
//! favourites (the Liked Worlds window), a bigmap keyed by the world's id (FACT, the schema;
//! OBSERVED the key, cl 2). An entry is `{0: world, 1: name, 2: time, 3: club name, 4: club, 5:
//! time}`, the times Windows FILETIMEs. A like brought a favourite `{0: world, 1: the club's name,
//! 2: now, 3: the club's name, 4: the club, 5: now}`, inserted with op 1, the map's count after it
//! on the tag (OBSERVED 2). The authority keeps the history on each world entry: the world's entry
//! taken out, a new one of `{0: world, 1: its name, 2: now}` put after the last key, the oldest
//! dropped past 10 (FACT, `FUN_1407ff790`).
//!
//! The client shows the heart liked when its world is among the favourites (FACT, `FUN_1407ffcc0`,
//! `FUN_14071f740`), and the world's like count is the world definition's f11, which the heart's
//! tooltip reads (FACT, `$LikeInstructionsSingular`/`Plural`, `FUN_1402c3619`).

use libretrv_codec::RawMessage;
use libretrv_content::binfab::{self, Field, Value};
use libretrv_entity::{BuildError, Delta, Obj, Val};

use super::events::net_event_message;
use crate::world::net_event::{self, Param};

/// The own world history and favourites (FACT, 0x114, index 138).
pub const WORLD_LOG_COMPONENT: u64 = 0x114;

/// 0x114's history field (FACT).
const HISTORY: u64 = 0;

/// 0x114's favourites field (FACT).
const FAVOURITES: u64 = 1;

/// The most history entries the authority keeps (FACT, `FUN_1407ff790`).
pub const HISTORY_LENGTH: usize = 10;

/// The world definition's like count (FACT, `FUN_1402abf00`; OBSERVED f11 + 1 after a like).
const LIKES_FIELD: u64 = 11;

/// Milliseconds from 1601-01-01 to 1970-01-01, FILETIME's epoch to Unix's.
const FILETIME_EPOCH_MS: i64 = 11_644_473_600_000;

/// One `WorldLogEntry`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    /// f0: the world's id on the wire (OBSERVED, the `WORLD_DATA` id).
    pub world: i64,
    /// f1: the world's name (OBSERVED the club's name for a liked club world).
    pub name: String,
    /// f2: when it was entered or liked, Unix ms (sent as a FILETIME, OBSERVED).
    pub at: i64,
    /// f3: the club's name, empty for another world (OBSERVED).
    pub club_name: String,
    /// f4: the club, the definition's f17 (OBSERVED); 0 for none.
    pub club: i64,
    /// f5: when it was last seen, Unix ms, as a FILETIME (OBSERVED: now at a like and at the login,
    /// meaning INFERRED); 0 to leave it out.
    pub seen: i64,
}

impl LogEntry {
    fn val(&self) -> Val {
        let mut entry = Obj::new()
            .with(0, Val::I64(self.world))
            .with(1, Val::Str(self.name.clone()))
            .with(2, Val::I64(filetime(self.at)));
        if !self.club_name.is_empty() {
            entry = entry.with(3, Val::Str(self.club_name.clone()));
        }
        if self.club != 0 {
            entry = entry.with(4, Val::I64(self.club));
        }
        if self.seen != 0 {
            entry = entry.with(5, Val::I64(filetime(self.seen)));
        }
        Val::Obj(entry)
    }
}

/// Unix ms `ms` as a Windows FILETIME, 100 ns since 1601 (OBSERVED in f2 and f5).
#[must_use]
pub fn filetime(ms: i64) -> i64 {
    ms.saturating_add(FILETIME_EPOCH_MS).saturating_mul(10_000)
}

/// The own 0x114 after the entry, which sent it at the client's defaults: f0 the history
/// `history` (key and entry) whole, and each of `favourites` inserted with op 1, as a like inserts
/// one (OBSERVED; the entry's own form was not captured).
///
/// # Errors
///
/// [`BuildError`] when a field does not fit the client's class, a bug here.
pub fn world_log_at_join(
    history: &[(u64, LogEntry)],
    favourites: &[LogEntry],
) -> Result<Delta, BuildError> {
    let mut delta = Delta::new(WORLD_LOG_COMPONENT)?;
    let history = history.iter().map(|(key, entry)| (*key, entry.val()));
    delta.set(HISTORY, Val::Map(history.collect()))?;
    for entry in favourites {
        delta.insert_entry(FAVOURITES, entry.world as u64, entry.val())?;
    }
    if !favourites.is_empty() {
        delta.map_count(FAVOURITES, favourites.len() as u64)?;
    }
    Ok(delta)
}

/// The own 0x114 delta of a like of `entry`'s world: inserted with op 1, `count` favourites after
/// it (OBSERVED 2).
///
/// # Errors
///
/// [`BuildError`] when a field does not fit the client's class, a bug here.
pub fn favourite_added(entry: &LogEntry, count: usize) -> Result<Delta, BuildError> {
    let mut delta = Delta::new(WORLD_LOG_COMPONENT)?;
    delta.insert_entry(FAVOURITES, entry.world as u64, entry.val())?;
    delta.map_count(FAVOURITES, count as u64)?;
    Ok(delta)
}

/// The own 0x114 delta of an unlike of `world`: removed with op 3, `count` favourites after it
/// (INFERRED, as [`favourite_added`]).
///
/// # Errors
///
/// [`BuildError`] when a field does not fit the client's class, a bug here.
pub fn favourite_removed(world: i64, count: usize) -> Result<Delta, BuildError> {
    let mut delta = Delta::new(WORLD_LOG_COMPONENT)?;
    delta.remove_entry(FAVOURITES, world as u64)?;
    delta.map_count(FAVOURITES, count as u64)?;
    Ok(delta)
}

/// `LikeStatusChanged (int64 player, bool liked)` on the heart `heart`, its 0x116 (index 139),
/// true written as 2 (OBSERVED 2, cl: `06 <player> 02 02`); the liker's client marks the heart
/// (FACT, `FUN_14071f560`).
#[must_use]
pub fn like_status_changed(heart: u64, player: u64, liked: bool) -> RawMessage {
    let player = i64::try_from(player).unwrap_or_default();
    let params = [Param::Int64(player), Param::Uint(if liked { 2 } else { 0 })];
    net_event_message(
        heart,
        net_event::LIKE_STATUS_CHANGED,
        &params,
        net_event::HEART_COMPONENT_ID,
    )
}

/// The world definition `world` (a whole `class_14094d980` body) with the like count `likes` in
/// f11; `None` when it does not read.
#[must_use]
pub fn with_world_likes(world: &[u8], likes: u32) -> Option<Vec<u8>> {
    let mut doc = binfab::parse_sections(world);
    if doc.failure.is_some() {
        return None;
    }
    let fields = &mut doc.sections.first_mut()?.fields;
    let value = Value::Varint(libretrv_codec::wire::zigzag_encode(i64::from(likes)));
    match fields.iter_mut().find(|field| field.number == LIKES_FIELD) {
        Some(field) => field.value = value,
        None => {
            let at = fields
                .iter()
                .position(|field| field.number > LIKES_FIELD)
                .unwrap_or(fields.len());
            let field = Field {
                number: LIKES_FIELD,
                value,
            };
            fields.insert(at, field);
        }
    }
    Some(binfab::encode_document(&doc))
}
