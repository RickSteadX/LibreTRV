//! Clubs: each club's row, its members by account with their rank, the ranks a club changed, its
//! blocklist, its world (migration 0019) and the zones of its world it changed (migration 0020).
//!
//! The store keeps what troved's club book (`trove_world::clubs`) decides; it checks only what its
//! tables need (a live club, a name free without regard to case, a rank 1 to 8 for a member, one
//! primary club per account). A club is made with its world row ([`Clubs::create`]), so the world a
//! club names is never missing, and every later write is a list of [`ClubChange`]s written in one
//! transaction ([`Clubs::write`]), each change with its audit row. Audit rows name clubs and
//! accounts by id and ranks by number, never a club's name or MOTD.
//!
//! A disband ([`ClubChange::Disband`]) marks the club and removes its members, ranks, blocks and
//! zones; the club row, its world row and whatever its chests hold ([`crate::ClubChestItems`],
//! migration 0021) stay in the store, detached, so that no deposited item is ever destroyed, and
//! the name is free again. A club's world is never deleted ([`crate::Worlds::delete`] refuses its
//! kinds).

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use time::OffsetDateTime;
use tracing::info;

use crate::Store;
use crate::accounts;
use crate::audit::{self, Actor};
use crate::encoding::is_unique_violation;
use crate::error::{Result, StoreError};
use crate::ids::{AccountId, ClubId, WorldId};
use crate::ts::{self, Ts};
use crate::worlds::WorldKind;

/// The longest club name (FACT: the Club Card's prompt takes 30 characters, `FUN_140230a30`).
pub const CLUB_NAME_MAX: usize = 30;

/// A club's row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClubRow {
    /// Its id.
    pub id: ClubId,
    /// Its name, as its maker typed it.
    pub name: String,
    /// `KClubType`: 0 a club with a world, 1 a vault club.
    pub kind: u8,
    /// The message of the day, empty for none.
    pub motd: String,
    /// Its world (kind [`WorldKind::Club`] or [`WorldKind::VaultClub`]).
    pub world: WorldId,
    /// When it was made.
    pub created_at: OffsetDateTime,
    /// When it was disbanded; `None` for a live club.
    pub disbanded_at: Option<OffsetDateTime>,
}

/// A member of a club, or an invited player (rank 1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberRow {
    /// The club.
    pub club: ClubId,
    /// The member's account.
    pub account: AccountId,
    /// The account's display name, read from the account ([`crate::Account::display_name`]);
    /// a [`ClubChange::Member`] does not write it.
    pub name: Option<String>,
    /// `KClubRank`, 1 Invited to 8 Master.
    pub rank: u8,
    /// When the member joined (or was invited), in Unix seconds.
    pub joined_at: i64,
    /// Whether the member joins the club's chat.
    pub join_chat: bool,
    /// The member's own order of its clubs (0x188 f3), lowest first.
    pub position: i64,
    /// Whether this is the member's primary club.
    pub primary: bool,
}

/// What a club changed of one rank: a custom name, its own permissions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RankRow {
    /// The club.
    pub club: ClubId,
    /// `KClubRank`, 0 to 8.
    pub rank: u8,
    /// A custom name, `None` for the rank's own.
    pub name: Option<String>,
    /// Its permissions, bit n for `KClubRankPermissions` n; `None` for data/clubs.yaml's default.
    pub permissions: Option<u32>,
}

/// What a club changed of one zone of its world.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZoneRow {
    /// The club.
    pub club: ClubId,
    /// The zone's key, its hex as the client packs it.
    pub zone: u32,
    /// The build mask a rank's must meet.
    pub mask: u32,
    /// Whether casual damage reaches it.
    pub damageable: bool,
}

/// A live club whole: its row, members, changed ranks, blocked accounts and changed zones.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClubRecord {
    /// The club's row.
    pub club: ClubRow,
    /// Its members and invites, by account.
    pub members: Vec<MemberRow>,
    /// The ranks it changed, by rank.
    pub ranks: Vec<RankRow>,
    /// The accounts it blocked, by id.
    pub blocked: Vec<AccountId>,
    /// The zones it changed, by key.
    pub zones: Vec<ZoneRow>,
}

/// Parameters for [`Clubs::create`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewClub {
    /// The club's name (1 to [`CLUB_NAME_MAX`] characters, without surrounding spaces).
    pub name: String,
    /// `KClubType`: 0 a club with a world, 1 a vault club.
    pub kind: u8,
    /// Its maker, its Master.
    pub creator: AccountId,
    /// Whether it becomes the maker's primary club.
    pub primary: bool,
    /// Its place in the maker's order.
    pub position: i64,
    /// When it was made, in Unix seconds (the maker's join).
    pub joined_at: i64,
    /// The club world template's version its world is made with ([`crate::World::recipe`]).
    pub template: u32,
}

/// One write to a club ([`Clubs::write`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClubChange {
    /// Adds the member or invite, or sets every value of one (its name aside).
    Member(MemberRow),
    /// Removes a member or an invite.
    RemoveMember {
        /// The club.
        club: ClubId,
        /// The member's account.
        account: AccountId,
    },
    /// Sets what the club changed of a rank; with no name and no permissions, the rank is the
    /// default again.
    Rank(RankRow),
    /// Sets the message of the day.
    Motd {
        /// The club.
        club: ClubId,
        /// The message, empty for none.
        motd: String,
    },
    /// Renames the club.
    Rename {
        /// The club.
        club: ClubId,
        /// Its new name.
        name: String,
    },
    /// Blocks an account from the club.
    Block {
        /// The club.
        club: ClubId,
        /// The account.
        account: AccountId,
    },
    /// Lifts a block.
    Unblock {
        /// The club.
        club: ClubId,
        /// The account.
        account: AccountId,
    },
    /// Sets what the club changed of a zone.
    Zone(ZoneRow),
    /// Disbands the club; its row, world and chests stay.
    Disband {
        /// The club.
        club: ClubId,
    },
}

/// The tables of a club's own rows, which a disband empties.
const CHILD_TABLES: [&str; 4] = ["club_members", "club_ranks", "club_blocks", "club_zones"];

const CLUB_COLUMNS: &str = "id, name, kind, motd, world_id, created_at, disbanded_at";

fn club_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ClubRow> {
    Ok(ClubRow {
        id: row.get(0)?,
        name: row.get(1)?,
        kind: row.get(2)?,
        motd: row.get(3)?,
        world: row.get(4)?,
        created_at: row.get::<_, Ts>(5)?.0,
        disbanded_at: row.get::<_, Option<Ts>>(6)?.map(|ts| ts.0),
    })
}

fn member_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<MemberRow> {
    Ok(MemberRow {
        club: row.get(0)?,
        account: row.get(1)?,
        name: row.get(2)?,
        rank: row.get(3)?,
        joined_at: row.get::<_, Ts>(4)?.0.unix_timestamp(),
        join_chat: row.get(5)?,
        position: row.get(6)?,
        primary: row.get(7)?,
    })
}

const MEMBER_SELECT: &str = "SELECT m.club_id, m.account_id, a.display_name, m.rank, m.joined_at, \
     m.join_chat, m.position, m.is_primary FROM club_members m JOIN accounts a ON a.id = m.account_id";

/// The name's key: names are unique without regard to case.
fn name_key(name: &str) -> String {
    name.to_lowercase()
}

/// Refuses a name the table cannot hold or a log line could be broken by.
fn check_name(name: &str) -> Result<()> {
    let length = name.chars().count();
    if !(1..=CLUB_NAME_MAX).contains(&length)
        || name.trim() != name
        || name.chars().any(char::is_control)
    {
        return Err(StoreError::InvalidInput(format!(
            "a club name is 1 to {CLUB_NAME_MAX} characters, without surrounding spaces or control characters"
        )));
    }
    Ok(())
}

fn unix(seconds: i64) -> Result<Ts> {
    OffsetDateTime::from_unix_timestamp(seconds)
        .map(Ts)
        .map_err(|_| StoreError::InvalidInput("a time out of range".into()))
}

/// The live club `club` (not disbanded), else [`StoreError::ClubNotFound`].
fn live_club(conn: &Connection, club: ClubId) -> Result<ClubRow> {
    conn.query_row(
        &format!("SELECT {CLUB_COLUMNS} FROM clubs WHERE id = ?1 AND disbanded_at IS NULL"),
        [club],
        club_from_row,
    )
    .optional()?
    .ok_or(StoreError::ClubNotFound(club))
}

/// The audit note: who asked, by account, when a player did, and what changed.
fn by_note(by: Option<AccountId>, note: &str) -> String {
    match by {
        Some(by) if note.is_empty() => format!("by account:{by}"),
        Some(by) => format!("by account:{by}; {note}"),
        None => note.to_owned(),
    }
}

/// Club operations; obtained from [`Store::clubs`].
pub struct Clubs<'s> {
    pub(crate) store: &'s mut Store,
}

impl Clubs<'_> {
    /// Makes a club, its world row (`club-<id>`, kind [`WorldKind::Club`] or
    /// [`WorldKind::VaultClub`], seed the club's id, recipe the template version) and its maker as
    /// its Master, in one transaction. Returns the club whole. Audited as `club.create`.
    pub fn create(&mut self, actor: Actor, new: &NewClub) -> Result<ClubRecord> {
        check_name(&new.name)?;
        let world_kind = match new.kind {
            0 => WorldKind::Club,
            1 => WorldKind::VaultClub,
            _ => return Err(StoreError::InvalidInput("a club's kind is 0 or 1".into())),
        };
        if new.template == 0 {
            return Err(StoreError::InvalidInput(
                "a club world template version is at least 1".into(),
            ));
        }
        let joined = unix(new.joined_at)?;
        let tx = self.store.conn.transaction()?;
        accounts::ensure_exists(&tx, new.creator)?;
        // AUTOINCREMENT gives the next id above every one given, so the world can be named after it.
        let next: i64 = tx.query_row(
            "SELECT coalesce((SELECT seq FROM sqlite_sequence WHERE name = 'clubs'), 0) + 1",
            [],
            |row| row.get(0),
        )?;
        let id = ClubId(next);
        let world_name = free_world_name(&tx, &format!("club-{next}"))?;
        let now = Ts(ts::now());
        tx.execute(
            "INSERT INTO worlds (name, kind, seed, created_at, recipe) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![world_name, world_kind, next, now, new.template],
        )?;
        let world = WorldId(tx.last_insert_rowid());
        let inserted = tx.execute(
            "INSERT INTO clubs (id, name, name_key, kind, world_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, new.name, name_key(&new.name), new.kind, world, now],
        );
        match inserted {
            Err(error) if is_unique_violation(&error) => return Err(StoreError::ClubNameTaken),
            other => other?,
        };
        let member = MemberRow {
            club: id,
            account: new.creator,
            name: None,
            rank: 8,
            joined_at: joined.0.unix_timestamp(),
            join_chat: true,
            position: new.position,
            primary: new.primary,
        };
        put_member(&tx, &member)?;
        let note = format!(
            "kind {}, world {world}, by account:{}",
            new.kind, new.creator
        );
        audit::note(&tx, actor, "club.create", &id.audit_target(), &note)?;
        let record = record(&tx, live_club(&tx, id)?)?;
        tx.commit()?;
        info!(club = %id, %world, %actor, "club created");
        Ok(record)
    }

    /// Takes back a creation whose card could not be taken: removes the club, its rows and its
    /// world row, still empty, in one transaction. Audited as `club.undo_create`.
    pub fn undo_create(&mut self, actor: Actor, club: ClubId) -> Result<()> {
        let tx = self.store.conn.transaction()?;
        let row = live_club(&tx, club)?;
        for table in CHILD_TABLES {
            tx.execute(&format!("DELETE FROM {table} WHERE club_id = ?1"), [club])?;
        }
        tx.execute("DELETE FROM clubs WHERE id = ?1", [club])?;
        tx.execute(
            "DELETE FROM worlds WHERE id = ?1 AND kind IN ('club', 'vault_club')",
            [row.world],
        )?;
        let note = format!("world {}", row.world);
        audit::note(&tx, actor, "club.undo_create", &club.audit_target(), &note)?;
        tx.commit()?;
        info!(%club, %actor, "club creation taken back");
        Ok(())
    }

    /// Writes `changes` in order in one transaction, each audited as `club.<change>` with `by`,
    /// the account whose request it was (none for an admin's or troved's own). A change to a club
    /// that is not live refuses the whole list.
    pub fn write(
        &mut self,
        actor: Actor,
        by: Option<AccountId>,
        changes: &[ClubChange],
    ) -> Result<()> {
        let tx = self.store.conn.transaction()?;
        for change in changes {
            let (club, action, note) = apply(&tx, change)?;
            audit::note(
                &tx,
                actor,
                action,
                &club.audit_target(),
                &by_note(by, &note),
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The club with this id, live or disbanded.
    pub fn get(&self, club: ClubId) -> Result<Option<ClubRow>> {
        Ok(self
            .store
            .conn
            .query_row(
                &format!("SELECT {CLUB_COLUMNS} FROM clubs WHERE id = ?1"),
                [club],
                club_from_row,
            )
            .optional()?)
    }

    /// The live clubs, by id.
    pub fn list(&self) -> Result<Vec<ClubRow>> {
        let mut statement = self.store.conn.prepare(&format!(
            "SELECT {CLUB_COLUMNS} FROM clubs WHERE disbanded_at IS NULL ORDER BY id"
        ))?;
        let rows = statement
            .query_map([], club_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Every live club whole, by id (what troved's club book loads at startup).
    pub fn live(&self) -> Result<Vec<ClubRecord>> {
        let conn = &self.store.conn;
        self.list()?
            .into_iter()
            .map(|club| record(conn, club))
            .collect()
    }

    /// The live club with this name, without regard to case.
    pub fn by_name(&self, name: &str) -> Result<Option<ClubRow>> {
        Ok(self
            .store
            .conn
            .query_row(
                &format!(
                    "SELECT {CLUB_COLUMNS} FROM clubs WHERE name_key = ?1 AND disbanded_at IS NULL"
                ),
                [name_key(name)],
                club_from_row,
            )
            .optional()?)
    }

    /// `account`'s memberships and invites in live clubs, in its order.
    pub fn clubs_of(&self, account: AccountId) -> Result<Vec<MemberRow>> {
        let mut statement = self.store.conn.prepare(&format!(
            "{MEMBER_SELECT} JOIN clubs c ON c.id = m.club_id \
             WHERE m.account_id = ?1 AND c.disbanded_at IS NULL ORDER BY m.position, m.club_id"
        ))?;
        let rows = statement
            .query_map([account], member_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
}

/// `base`, or `base-<n>` with the lowest `n` from 2 that no world is named.
fn free_world_name(tx: &Transaction<'_>, base: &str) -> Result<String> {
    let taken = |name: &str| -> Result<bool> {
        Ok(tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM worlds WHERE name = ?1)",
            [name],
            |row| row.get(0),
        )?)
    };
    if !taken(base)? {
        return Ok(base.to_owned());
    }
    for n in 2.. {
        let name = format!("{base}-{n}");
        if !taken(&name)? {
            return Ok(name);
        }
    }
    unreachable!("some suffix is free")
}

fn record(conn: &Connection, club: ClubRow) -> Result<ClubRecord> {
    let id = club.id;
    let mut members = conn.prepare_cached(&format!(
        "{MEMBER_SELECT} WHERE m.club_id = ?1 ORDER BY m.account_id"
    ))?;
    let members = members
        .query_map([id], member_from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut ranks = conn.prepare_cached(
        "SELECT club_id, rank, name, permissions FROM club_ranks WHERE club_id = ?1 ORDER BY rank",
    )?;
    let ranks = ranks
        .query_map([id], |row| {
            Ok(RankRow {
                club: row.get(0)?,
                rank: row.get(1)?,
                name: row.get(2)?,
                permissions: row.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut blocked = conn.prepare_cached(
        "SELECT account_id FROM club_blocks WHERE club_id = ?1 ORDER BY account_id",
    )?;
    let blocked = blocked
        .query_map([id], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut zones = conn.prepare_cached(
        "SELECT club_id, zone, mask, damageable FROM club_zones WHERE club_id = ?1 ORDER BY zone",
    )?;
    let zones = zones
        .query_map([id], |row| {
            Ok(ZoneRow {
                club: row.get(0)?,
                zone: row.get(1)?,
                mask: row.get(2)?,
                damageable: row.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(ClubRecord {
        club,
        members,
        ranks,
        blocked,
        zones,
    })
}

fn put_member(tx: &Transaction<'_>, member: &MemberRow) -> Result<()> {
    tx.execute(
        "INSERT INTO club_members (club_id, account_id, rank, joined_at, join_chat, position, is_primary)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (club_id, account_id) DO UPDATE SET rank = excluded.rank,
             joined_at = excluded.joined_at, join_chat = excluded.join_chat,
             position = excluded.position, is_primary = excluded.is_primary",
        params![
            member.club,
            member.account,
            member.rank,
            unix(member.joined_at)?,
            member.join_chat,
            member.position,
            member.primary
        ],
    )?;
    Ok(())
}

/// Writes one change: its club, audit action and note.
fn apply(tx: &Transaction<'_>, change: &ClubChange) -> Result<(ClubId, &'static str, String)> {
    let done = match change {
        ClubChange::Member(member) => {
            live_club(tx, member.club)?;
            put_member(tx, member)?;
            let primary = if member.primary { ", primary" } else { "" };
            let note = format!("account:{} rank {}{primary}", member.account, member.rank);
            (member.club, "club.member", note)
        }
        ClubChange::RemoveMember { club, account } => {
            live_club(tx, *club)?;
            tx.execute(
                "DELETE FROM club_members WHERE club_id = ?1 AND account_id = ?2",
                params![club, account],
            )?;
            (*club, "club.member_remove", format!("account:{account}"))
        }
        ClubChange::Rank(rank) => {
            live_club(tx, rank.club)?;
            if rank.name.is_none() && rank.permissions.is_none() {
                tx.execute(
                    "DELETE FROM club_ranks WHERE club_id = ?1 AND rank = ?2",
                    params![rank.club, rank.rank],
                )?;
            } else {
                tx.execute(
                    "INSERT INTO club_ranks (club_id, rank, name, permissions) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT (club_id, rank) DO UPDATE SET name = excluded.name,
                         permissions = excluded.permissions",
                    params![rank.club, rank.rank, rank.name, rank.permissions],
                )?;
            }
            let permissions = rank
                .permissions
                .map_or_else(|| "default".to_owned(), |bits| format!("{bits:#x}"));
            let note = format!("rank {} permissions {permissions}", rank.rank);
            (rank.club, "club.rank", note)
        }
        ClubChange::Motd { club, motd } => {
            live_club(tx, *club)?;
            tx.execute(
                "UPDATE clubs SET motd = ?1 WHERE id = ?2",
                params![motd, club],
            )?;
            (*club, "club.motd", String::new())
        }
        ClubChange::Rename { club, name } => {
            check_name(name)?;
            live_club(tx, *club)?;
            let renamed = tx.execute(
                "UPDATE clubs SET name = ?1, name_key = ?2 WHERE id = ?3",
                params![name, name_key(name), club],
            );
            match renamed {
                Err(error) if is_unique_violation(&error) => {
                    return Err(StoreError::ClubNameTaken);
                }
                other => other?,
            };
            (*club, "club.rename", String::new())
        }
        ClubChange::Block { club, account } => {
            live_club(tx, *club)?;
            tx.execute(
                "INSERT INTO club_blocks (club_id, account_id) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
                params![club, account],
            )?;
            (*club, "club.block", format!("account:{account}"))
        }
        ClubChange::Unblock { club, account } => {
            live_club(tx, *club)?;
            tx.execute(
                "DELETE FROM club_blocks WHERE club_id = ?1 AND account_id = ?2",
                params![club, account],
            )?;
            (*club, "club.unblock", format!("account:{account}"))
        }
        ClubChange::Zone(zone) => {
            live_club(tx, zone.club)?;
            tx.execute(
                "INSERT INTO club_zones (club_id, zone, mask, damageable) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (club_id, zone) DO UPDATE SET mask = excluded.mask,
                     damageable = excluded.damageable",
                params![zone.club, zone.zone, zone.mask, zone.damageable],
            )?;
            let note = format!(
                "zone {:#x} mask {:#x} damageable {}",
                zone.zone, zone.mask, zone.damageable
            );
            (zone.club, "club.zone", note)
        }
        ClubChange::Disband { club } => {
            let row = live_club(tx, *club)?;
            tx.execute(
                "UPDATE clubs SET disbanded_at = ?1 WHERE id = ?2",
                params![Ts(ts::now()), club],
            )?;
            for table in CHILD_TABLES {
                tx.execute(&format!("DELETE FROM {table} WHERE club_id = ?1"), [club])?;
            }
            let note = format!("world {} kept", row.world);
            (*club, "club.disband", note)
        }
    };
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clubs_and_their_ranks_survive_a_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("troved.db");
        let operator = Actor::Admin { uid: 1, pid: 1 };
        let (a, b, club, world) = {
            let mut store = Store::open(&path).unwrap();
            let a = store.accounts().allow(operator, "zq-a", None).unwrap().id;
            let b = store.accounts().allow(operator, "zq-b", None).unwrap().id;
            let new = NewClub {
                name: "Zq Builders".into(),
                kind: 0,
                creator: a,
                primary: true,
                position: 0,
                joined_at: 1_700_000_000,
                template: 1,
            };
            let made = store.clubs().create(Actor::server(), &new).unwrap();
            let (club, world) = (made.club.id, made.club.world);
            let taken = NewClub {
                name: "zq builders".into(),
                creator: b,
                ..new.clone()
            };
            assert!(matches!(
                store.clubs().create(Actor::server(), &taken),
                Err(StoreError::ClubNameTaken)
            ));
            let member = MemberRow {
                club,
                account: b,
                name: None,
                rank: 3,
                joined_at: 1_700_000_100,
                join_chat: false,
                position: 0,
                primary: true,
            };
            let rank = RankRow {
                club,
                rank: 3,
                name: Some("Crew".into()),
                permissions: Some(0b101),
            };
            let zone = ZoneRow {
                club,
                zone: 0xFFFF_0001,
                mask: 0x8000_0000,
                damageable: false,
            };
            let changes = [
                ClubChange::Member(member),
                ClubChange::Rank(rank),
                ClubChange::Zone(zone),
            ];
            store
                .clubs()
                .write(Actor::server(), Some(a), &changes)
                .unwrap();
            let deposit = crate::ChestRow {
                slot: 3,
                prefab: "item/zq_ore".into(),
                count: 7,
                data: None,
            };
            store
                .club_chest_items()
                .write(club, true, &[deposit], &[])
                .unwrap();
            (a, b, club, world)
        };
        let mut store = Store::open(&path).unwrap();
        let live = store.clubs().live().unwrap();
        assert_eq!(live.len(), 1);
        let record = &live[0];
        assert_eq!(
            (record.club.name.as_str(), record.club.world),
            ("Zq Builders", world)
        );
        let ranks: Vec<_> = record.members.iter().map(|m| (m.account, m.rank)).collect();
        assert_eq!(ranks, [(a, 8), (b, 3)]);
        assert!(!record.members[1].join_chat && record.members[1].primary);
        assert_eq!(record.ranks[0].permissions, Some(0b101));
        assert_eq!(
            (
                record.zones[0].zone,
                record.zones[0].mask,
                record.zones[0].damageable
            ),
            (0xFFFF_0001, 0x8000_0000, false)
        );
        let row = store.worlds().get(world).unwrap().unwrap();
        assert_eq!((row.kind, row.recipe), (WorldKind::Club, Some(1)));
        // A disband keeps the club's world row and frees its name.
        let disband = [ClubChange::Disband { club }];
        store
            .clubs()
            .write(Actor::server(), Some(a), &disband)
            .unwrap();
        assert!(store.clubs().live().unwrap().is_empty());
        assert!(
            store
                .clubs()
                .get(club)
                .unwrap()
                .unwrap()
                .disbanded_at
                .is_some()
        );
        assert!(store.worlds().get(world).unwrap().is_some());
        assert!(store.worlds().delete(Actor::server(), world).is_err());
        // And what its officer chest holds, the club chest empty.
        let kept = store.club_chest_items().load(club, true).unwrap();
        assert_eq!(
            kept.iter()
                .map(|row| (row.slot, row.count))
                .collect::<Vec<_>>(),
            [(3, 7)]
        );
        assert!(
            store
                .club_chest_items()
                .load(club, false)
                .unwrap()
                .is_empty()
        );
        let again = NewClub {
            name: "ZQ BUILDERS".into(),
            kind: 1,
            creator: b,
            primary: false,
            position: 1,
            joined_at: 1_700_000_200,
            template: 1,
        };
        let vault = store.clubs().create(Actor::server(), &again).unwrap();
        assert!(vault.club.id > club);
        let row = store.worlds().get(vault.club.world).unwrap().unwrap();
        assert_eq!(row.kind, WorldKind::VaultClub);
        store
            .clubs()
            .undo_create(Actor::server(), vault.club.id)
            .unwrap();
        assert!(store.worlds().get(vault.club.world).unwrap().is_none());
    }
}
