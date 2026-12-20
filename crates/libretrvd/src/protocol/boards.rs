//! A leaderboard's answer, `WORLD_LEADERBOARD_ENTRIES` (its handler `FUN_14025a710`). f1 is the
//! request's id, f3 the board, f4 the rows of the board and f5 the rows sent. f6 to f8 are the
//! player's score, position and shown rank, f9 the result, and f10 false (the ids are accounts,
//! not clubs). f0 and f2 are left out (unknown).

use libretrv_codec::wire::{put_varint, zigzag_encode};
use libretrv_codec::{F64Bits, Message, RawMessage, Secret};
use libretrv_entity::{Body, BuildError, Delta, Obj, Val};

use super::wire;

/// f9 when the request was answered.
pub const BOARD_OK: i32 = 0;
/// f9 when the store could not be read: "$Leaderboard_ServerUnavailable".
pub const BOARD_UNAVAILABLE: i32 = 1;
/// f9 past the rate limit: "$Leaderboard_Throttled".
pub const BOARD_THROTTLED: i32 = 3;

/// The own entity's leaderboards (component 0x2D4, index 362).
pub const LEADERBOARDS_COMPONENT: u64 = 0x2D4;

/// The own entity's 0x2D4 at its entry: f1 the favourite boards `favorites`.
pub fn board_favorites_body(favorites: &[i64]) -> Result<Body, BuildError> {
    let mut body = Body::new(LEADERBOARDS_COMPONENT)?;
    body.set(1, favorites_list(favorites))?;
    Ok(body)
}

/// The own entity's 0x2D4 delta to the favourite boards `favorites`: f1 whole.
pub fn board_favorites_delta(favorites: &[i64]) -> Result<Delta, BuildError> {
    let mut delta = Delta::new(LEADERBOARDS_COMPONENT)?;
    delta.set(1, favorites_list(favorites))?;
    Ok(delta)
}

/// The `leaderboardcontest` service's component (0x2E6, index 371).
pub const CONTESTS_COMPONENT: u64 = 0x2E6;

/// A contest's reward tier: its claim key, the least score, the worst rank (below 1 any) and an
/// int (unknown).
pub type ContestTier = (String, f64, i64, i64);

/// The 0x2E6 of `periods`, per `KLeaderboardResetType` (never, daily, weekly) its contests, each
/// a board and its tiers, ending at `ends` (Unix ms; 0 for none): f2 0.0, f3 the
/// contests `{0: board, 1: board, 2: tiers}`, f4 the ends.
pub fn contests_body(
    periods: [Vec<(i64, &[ContestTier])>; 3],
    ends: [i64; 3],
) -> Result<Vec<u8>, BuildError> {
    let tier = |(key, score, rank, other): &ContestTier| {
        let tier = Obj::new()
            .with(0, Val::Str(key.clone()))
            .with(1, Val::F64(*score));
        Val::Obj(tier.with(2, Val::Int(*rank)).with(3, Val::Int(*other)))
    };
    let contest = |(board, tiers): &(i64, &[ContestTier])| {
        let tiers = Val::List(tiers.iter().map(tier).collect());
        let contest = Obj::new()
            .with(0, Val::Int(*board))
            .with(1, Val::I64(*board));
        Val::Obj(contest.with(2, tiers))
    };
    let period = |contests: &Vec<(i64, &[ContestTier])>| {
        Val::Obj(Obj::new().with(0, Val::List(contests.iter().map(contest).collect())))
    };
    let end = |ms: i64| Val::Obj(Obj::new().with(0, Val::I64(ms)));
    let mut body = Body::new(CONTESTS_COMPONENT)?;
    body.set(2, Val::F32(0.0))?
        .set(3, Val::List(periods.iter().map(period).collect()))?
        .set(4, Val::List(ends.into_iter().map(end).collect()))?;
    Ok(body.encode())
}

fn favorites_list(favorites: &[i64]) -> Val {
    Val::List(favorites.iter().copied().map(Val::I64).collect())
}

#[derive(Debug, Clone, PartialEq)]
pub struct BoardRow {
    /// Its account, the player's social id (0x00 s1 f3).
    pub id: i64,
    pub score: f64,
    /// Its position, unique, from 1.
    pub position: i32,
    /// Its shown rank, which equal scores share (1, 1, 3).
    pub rank: i32,
    /// The account's display name.
    pub name: String,
}

/// The answer to request `request` of `board`, which holds `size` rows: `rows`, and the player's
/// own row when it is on the board, with result `result`.
#[must_use]
pub fn board_entries(
    head: (i64, i64, i32),
    rows: &[BoardRow],
    own: Option<&BoardRow>,
    result: i32,
) -> RawMessage {
    entries(head, rows, own, result, false)
}

/// [`board_entries`] of a board of clubs (board 1100): each row a club, `own` the player's
/// primary club's, f10 true (`FUN_140349be0`: the ids are clubs, the own one the 0xC4's
/// primary club).
#[must_use]
pub fn club_board_entries(
    head: (i64, i64, i32),
    rows: &[BoardRow],
    own: Option<&BoardRow>,
) -> RawMessage {
    entries(head, rows, own, BOARD_OK, true)
}

fn entries(
    (request, board, size): (i64, i64, i32),
    rows: &[BoardRow],
    own: Option<&BoardRow>,
    result: i32,
    clubs: bool,
) -> RawMessage {
    // The reader `FUN_1407f37f0`: a u32 count, then per row a zigzag id, an f64, the zigzag
    // position and rank, and the name with a varint length.
    let rows_list = crate::telemetry::lists::List::LeaderboardRows;
    crate::telemetry::lists::listed(rows_list, rows.len(), None);
    let mut records = u32::try_from(rows.len())
        .unwrap_or(u32::MAX)
        .to_le_bytes()
        .to_vec();
    for row in rows {
        put_varint(&mut records, zigzag_encode(row.id));
        records.extend_from_slice(&row.score.to_le_bytes());
        put_varint(&mut records, zigzag_encode(row.position.into()));
        put_varint(&mut records, zigzag_encode(row.rank.into()));
        put_varint(&mut records, row.name.len() as u64);
        records.extend_from_slice(row.name.as_bytes());
    }
    wire::WorldLeaderboardEntries {
        unknown_1: Some(request),
        unknown_3: Some(board),
        unknown_4: Some(size),
        records: Secret::new(records),
        unknown_6: own.map(|own| F64Bits::from_f64(own.score)),
        unknown_7: Some(own.map_or(-1, |own| own.position)),
        unknown_8: Some(own.map_or(-1, |own| own.rank)),
        unknown_9: Some(result),
        unknown_10: Some(clubs),
        ..wire::WorldLeaderboardEntries::default()
    }
    .to_raw()
}
