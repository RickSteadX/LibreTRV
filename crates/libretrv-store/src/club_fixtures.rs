//! Club fixtures (migration 0032): each club's Clubit vault and the day its Clubit Stand last paid,
//! the fixtures it owns past its starting two or changed (their tier, paid-until time and place),
//! and each member's donations.
//!
//! The store keeps what trvd's club book decides (`libretrv_world::club_fixtures`). Its writes are
//! [`FixtureChange`]s inside a [`crate::ClubChange::Fixture`], so a fixture's purchase, a donation's
//! item take or a rent's payment is one transaction with the rest of its request. Money is written
//! as a change, never as a balance: a payment the vault does not hold, a second payment of one
//! period or a second stand payout of one day fails the whole transaction, so two requests that
//! both judged by a book read before the other's write cannot both pass.

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::error::{Result, StoreError};
use crate::ids::{AccountId, ClubId};

/// A fixture a club owns: its slot of the club's `clubfixtures` (0x330), its prefab, tier and
/// paid-until time, and its place in the club's world when it stands there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FixtureRow {
    /// The club.
    pub club: ClubId,
    /// Its slot, from 0.
    pub slot: u32,
    /// Its prefab, `placeable/fixture/<name>`.
    pub prefab: String,
    /// Its tier, 0 to 2.
    pub tier: u8,
    /// The end of the last rent period paid, in Unix milliseconds; 0 for never.
    pub paid_until: i64,
    /// Where it stands; `None` for a fixture the club holds unplaced.
    pub place: Option<FixturePlace>,
}

/// Where a placed fixture stands: its place (a `KFixtureType` and an index in that type's group)
/// and its blueprint's origin, turns and placer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FixturePlace {
    /// `KFixtureType`, 0 to 4.
    pub kind: u8,
    /// The place in its type's group, from 0.
    pub index: u8,
    /// The blueprint's origin cell.
    pub at: [i32; 3],
    /// Its quarter turns, 0 to 3.
    pub turns: u8,
    /// The account that placed it.
    pub by: AccountId,
}

/// A club's fixtures, vault and donations as stored ([`crate::ClubRecord::fixtures`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClubFixtureRows {
    /// The Clubits in the vault.
    pub clubits: i64,
    /// The game day (days since the 1970-01-01 11:00 UTC reset) the Clubit Stand last paid; −1
    /// for never.
    pub stand_day: i64,
    /// The fixtures with a row, by slot.
    pub fixtures: Vec<FixtureRow>,
    /// Each member's Clubits donated, by account.
    pub donations: Vec<(AccountId, i64)>,
}

/// One write of a club's fixtures ([`crate::ClubChange::Fixture`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FixtureChange {
    /// Adds `delta` Clubits to the vault (a payment is negative). Fails below 0, and above `cap`
    /// when it adds (`None` for no cap).
    Clubits {
        /// The club.
        club: ClubId,
        /// The change.
        delta: i64,
        /// The vault's cap.
        cap: Option<i64>,
    },
    /// Sets the fixture of its slot: bought, placed, removed or upgraded. Fails when the slot holds
    /// another fixture; a later paid-until time stored meanwhile stays.
    Fixture(FixtureRow),
    /// The fixture of `slot` paid to `until`; fails when it was paid that far already.
    Paid {
        /// The club.
        club: ClubId,
        /// Its slot.
        slot: u32,
        /// The period's end, Unix milliseconds.
        until: i64,
    },
    /// Adds `clubits` to `account`'s donations.
    Donated {
        /// The club.
        club: ClubId,
        /// The member.
        account: AccountId,
        /// How many.
        clubits: i64,
    },
    /// The Clubit Stand paid on game day `day`; fails when it paid that day already.
    StandPaid {
        /// The club.
        club: ClubId,
        /// The game day.
        day: i64,
    },
}

impl FixtureChange {
    /// The club it writes.
    #[must_use]
    pub fn club(&self) -> ClubId {
        match self {
            Self::Fixture(row) => row.club,
            Self::Clubits { club, .. }
            | Self::Paid { club, .. }
            | Self::Donated { club, .. }
            | Self::StandPaid { club, .. } => *club,
        }
    }
}

/// The tables of a club's fixture rows, which a purge deletes (a disband keeps them, as it keeps
/// the chests: the club's Clubits are its own).
pub(crate) const FIXTURE_TABLES: [&str; 3] = ["club_vaults", "club_fixtures", "club_donations"];

/// `club`'s rows ([`ClubFixtureRows`]).
pub(crate) fn rows(conn: &Connection, club: ClubId) -> Result<ClubFixtureRows> {
    let vault: Option<(i64, i64)> = conn
        .query_row(
            "SELECT clubits, stand_day FROM club_vaults WHERE club_id = ?1",
            [club],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let (clubits, stand_day) = vault.unwrap_or((0, -1));
    let mut fixtures = conn.prepare_cached(
        "SELECT slot, prefab, tier, paid_until, place_kind, place_index, x, y, z, turns, placed_by
         FROM club_fixtures WHERE club_id = ?1 ORDER BY slot",
    )?;
    let fixtures = fixtures
        .query_map([club], |row| {
            let kind: Option<u8> = row.get(4)?;
            let place = match kind {
                Some(kind) => Some(FixturePlace {
                    kind,
                    index: row.get(5)?,
                    at: [row.get(6)?, row.get(7)?, row.get(8)?],
                    turns: row.get(9)?,
                    by: row.get(10)?,
                }),
                None => None,
            };
            Ok(FixtureRow {
                club,
                slot: row.get(0)?,
                prefab: row.get(1)?,
                tier: row.get(2)?,
                paid_until: row.get(3)?,
                place,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut donations = conn.prepare_cached(
        "SELECT account_id, clubits FROM club_donations WHERE club_id = ?1 ORDER BY account_id",
    )?;
    let donations = donations
        .query_map([club], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(ClubFixtureRows {
        clubits,
        stand_day,
        fixtures,
        donations,
    })
}

/// A refusal of a write the rows do not allow: nothing of its transaction is kept.
fn refused(what: &str) -> StoreError {
    StoreError::InvalidInput(format!("a club fixture write refused: {what}"))
}

/// Writes one change: its club, audit action and note (`crate::clubs`' `apply`).
pub(crate) fn apply(
    tx: &Transaction<'_>,
    change: &FixtureChange,
) -> Result<(ClubId, &'static str, String)> {
    let vault_row = |club: ClubId| {
        tx.execute(
            "INSERT INTO club_vaults (club_id) VALUES (?1) ON CONFLICT (club_id) DO NOTHING",
            [club],
        )
    };
    Ok(match change {
        FixtureChange::Clubits { club, delta, cap } => {
            vault_row(*club)?;
            let cap = cap.filter(|_| *delta > 0).unwrap_or(i64::MAX);
            let changed = tx.execute(
                "UPDATE club_vaults SET clubits = clubits + ?1
                 WHERE club_id = ?2 AND clubits + ?1 >= 0 AND clubits + ?1 <= ?3",
                params![delta, club, cap],
            )?;
            if changed == 0 {
                return Err(refused("the vault cannot take that"));
            }
            (*club, "club.clubits", format!("{delta:+}"))
        }
        FixtureChange::Fixture(row) => {
            let place = row.place.as_ref();
            // A slot keeps its fixture, and a payment made meanwhile stays.
            let changed = tx.execute(
                "INSERT INTO club_fixtures (club_id, slot, prefab, tier, paid_until, place_kind,
                     place_index, x, y, z, turns, placed_by)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                 ON CONFLICT (club_id, slot) DO UPDATE SET tier = excluded.tier,
                     paid_until = max(paid_until, excluded.paid_until),
                     place_kind = excluded.place_kind, place_index = excluded.place_index,
                     x = excluded.x, y = excluded.y, z = excluded.z, turns = excluded.turns,
                     placed_by = excluded.placed_by
                 WHERE prefab = excluded.prefab",
                params![
                    row.club,
                    row.slot,
                    row.prefab,
                    row.tier,
                    row.paid_until,
                    place.map(|p| p.kind),
                    place.map(|p| p.index),
                    place.map(|p| p.at[0]),
                    place.map(|p| p.at[1]),
                    place.map(|p| p.at[2]),
                    place.map(|p| p.turns),
                    place.map(|p| p.by),
                ],
            )?;
            if changed == 0 {
                return Err(refused("the slot holds another fixture"));
            }
            let at = place.map_or_else(
                || "unplaced".to_owned(),
                |p| format!("place {}.{}", p.kind, p.index),
            );
            let note = format!("slot {} {} tier {}, {at}", row.slot, row.prefab, row.tier);
            (row.club, "club.fixture", note)
        }
        FixtureChange::Paid { club, slot, until } => {
            let changed = tx.execute(
                "UPDATE club_fixtures SET paid_until = ?1
                 WHERE club_id = ?2 AND slot = ?3 AND paid_until < ?1",
                params![until, club, slot],
            )?;
            if changed == 0 {
                return Err(refused("the fixture is paid already, or none"));
            }
            (
                *club,
                "club.fixture_paid",
                format!("slot {slot} to {until}"),
            )
        }
        FixtureChange::Donated {
            club,
            account,
            clubits,
        } => {
            tx.execute(
                "INSERT INTO club_donations (club_id, account_id, clubits) VALUES (?1, ?2, ?3)
                 ON CONFLICT (club_id, account_id) DO UPDATE SET clubits = clubits + excluded.clubits",
                params![club, account, clubits],
            )?;
            let note = format!("account:{account} {clubits}");
            (*club, "club.donated", note)
        }
        FixtureChange::StandPaid { club, day } => {
            vault_row(*club)?;
            let changed = tx.execute(
                "UPDATE club_vaults SET stand_day = ?1 WHERE club_id = ?2 AND stand_day < ?1",
                params![day, club],
            )?;
            if changed == 0 {
                return Err(refused("the stand paid that day already"));
            }
            (*club, "club.stand_paid", format!("day {day}"))
        }
    })
}
