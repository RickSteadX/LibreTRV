//! The own world history and favourites, component 0x114 (index 138), and the Homeworld
//! Heart's like.

use libretrv_codec::RawMessage;
use libretrv_content::binfab::{self, Field, Value};
use libretrv_entity::{BuildError, Delta, Obj, Val};

use super::events::net_event_message;
use crate::world::net_event::{self, Param};

/// The own world history and favourites (0x114, index 138).
pub const WORLD_LOG_COMPONENT: u64 = 0x114;

/// 0x114's history field.
const HISTORY: u64 = 0;

/// 0x114's favourites field.
const FAVOURITES: u64 = 1;

/// The most history entries the authority keeps (`FUN_1407ff790`).
pub const HISTORY_LENGTH: usize = 10;

/// The world definition's like count (`FUN_1402abf00`; seen f11 + 1 after a like).
const LIKES_FIELD: u64 = 11;

/// Milliseconds from 1601-01-01 to 1970-01-01, FILETIME's epoch to Unix's.
const FILETIME_EPOCH_MS: i64 = 11_644_473_600_000;

/// One `WorldLogEntry`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    /// f0: the world's id on the wire (the `WORLD_DATA` id).
    pub world: i64,
    /// f1: the world's name (the club's name for a liked club world).
    pub name: String,
    /// f2: when it was entered or liked, Unix ms (sent as a FILETIME, seen).
    pub at: i64,
    /// f3: the club's name, empty for another world.
    pub club_name: String,
    /// f4: the club, the definition's f17; 0 for none.
    pub club: i64,
    /// f5: probably when it was last seen, Unix ms, as a FILETIME (now at a like and at
    /// the login); 0 to leave it out.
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

/// Unix ms `ms` as a Windows FILETIME, 100 ns since 1601.
#[must_use]
pub fn filetime(ms: i64) -> i64 {
    ms.saturating_add(FILETIME_EPOCH_MS).saturating_mul(10_000)
}

/// The own 0x114 after the entry, which sent it at the client's defaults. f0 is the history
/// `history` (key and entry) whole. Each of `favourites` is inserted with op 1, as a like inserts
/// one (the entry's own form was not captured).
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
/// it (2).
pub fn favourite_added(entry: &LogEntry, count: usize) -> Result<Delta, BuildError> {
    let mut delta = Delta::new(WORLD_LOG_COMPONENT)?;
    delta.insert_entry(FAVOURITES, entry.world as u64, entry.val())?;
    delta.map_count(FAVOURITES, count as u64)?;
    Ok(delta)
}

/// The own 0x114 delta of an unlike of `world`: removed with op 3, `count` favourites after it.
pub fn favourite_removed(world: i64, count: usize) -> Result<Delta, BuildError> {
    let mut delta = Delta::new(WORLD_LOG_COMPONENT)?;
    delta.remove_entry(FAVOURITES, world as u64)?;
    delta.map_count(FAVOURITES, count as u64)?;
    Ok(delta)
}

/// `LikeStatusChanged (int64 player, bool liked)` on the heart `heart`, its 0x116 (index 139),
/// true written as 2 (2, cl: `06 <player> 02 02`); the liker's client marks the heart
/// (`FUN_14071f560`).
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
