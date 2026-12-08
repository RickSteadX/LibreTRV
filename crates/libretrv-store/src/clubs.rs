//! Clubs: each club's row, its members by account with their rank, the ranks a club changed, its
//! blocklist, its world (migration 0019), the zones of its world it changed (migration 0020), the
//! builders of its zones restricted by account (migration 0029), its fixture auto-pay
//! (migration 0030), its experience, its members' power ranks and times online, and its log
//! (migration 0031), its fixtures, vault and donations (migration 0032,
//! [`crate::club_fixtures`]), its Rally's heroes (migration 0033), and its Club HQ opt-out, its
//! world's own name and each club account's last primary change (migration 0034,
//! [`Clubs::accounts`]).
//!
//! The store keeps what trvd's club book (`libretrv_world::clubs`) decides; it checks only what its
//! tables need (a live club, a name free without regard to case, a rank 1 to 8 for a member, one
//! primary club per account). A club is made with its world row ([`Clubs::create`]), so the world a
//! club names is never missing, and every later write is a list of [`ClubChange`]s written in one
//! transaction ([`Clubs::write`]), each change with its audit row. Audit rows name clubs and
//! accounts by id and ranks by number, never a club's name or MOTD.
//!
//! A disband ([`ClubChange::Disband`]) marks the club and removes its members, ranks, blocks and
//! zones; the club row, its world row and whatever its chests hold ([`crate::ClubChestItems`],
//! migration 0021) stay in the store, detached, so that no deposited item is ever destroyed, and
//! the name is free again. An admin lists the detached clubs ([`Clubs::detached`]), brings one
//! back under a Master ([`Clubs::restore`]), or deletes one and its world for good
//! ([`Clubs::purge`]), never while its storage holds an item. [`crate::Worlds::delete`] refuses a
//! club's world.

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use time::OffsetDateTime;
use tracing::info;

use crate::Store;
use crate::accounts;
use crate::audit::{self, Actor};
use crate::encoding::is_unique_violation;
use crate::error::{Result, StoreError};
use crate::ids::{AccountId, ClubId, WorldId};
use crate::items::{self, ItemRow};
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
    /// Whether it pays its fixtures' upkeep itself.
    pub fixture_auto_pay: bool,
    /// Its experience within its level.
    pub experience: i64,
    /// Its level.
    pub level: i64,
    /// Its experience of the day that ends at `day_ends`.
    pub experience_today: i64,
    /// When the day of `experience_today` ends, Unix ms (0 before its first experience).
    pub day_ends: i64,
    /// Whether it opted out of the hub's Club HQ portals (`SetAllowInClubHQ`).
    pub hq_opt_out: bool,
    /// Its world's own name (`/renameworld`), `None` for the club's name.
    pub world_name: Option<String>,
    /// Its world's text ID (`SetWorldTextId`), `None` for none.
    pub world_text_id: Option<String>,
}

/// What the club book keeps of an account across restarts ([`Clubs::accounts`]): its last
/// primary-club change, Unix seconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClubAccount {
    /// The account.
    pub account: AccountId,
    /// Its last primary-club change (a member row's primary flag turned), `None` for none.
    pub primary_at: Option<i64>,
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
    /// The member's power rank when it was last seen ([`Clubs::seen`]).
    pub power_rank: i64,
    /// When the member was last online, Unix ms; `None` before its first logout.
    pub last_online: Option<i64>,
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
    /// Whether it restricts by account: only its builders ([`ClubChange::Builder`]) may build
    /// there.
    pub by_account: bool,
}

/// A hero at one of a club's Hero Rally Points (libretrv-world `club_heroes`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeroRow {
    /// The club.
    pub club: ClubId,
    /// The Hero Rally Point, 0 to 4.
    pub slot: u8,
    /// The hero's prefab (`npc/fixtures/adventure_boot_muddy`).
    pub prefab: String,
    /// When its batch was rolled, Unix ms.
    pub rolled_at: i64,
    /// When it came, Unix ms.
    pub summoned_at: i64,
    /// How long it stays from then, in seconds.
    pub stay_s: i64,
    /// The member who summoned it; `None` for one that came by itself.
    pub summoner: Option<AccountId>,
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
    /// The accounts it named builders of a zone, by zone, then account.
    pub builders: Vec<(u32, AccountId)>,
    /// Its log, by sequence.
    pub log: Vec<LogRow>,
    /// The display names of the accounts its log names, by account.
    pub log_names: Vec<(AccountId, Option<String>)>,
    /// Its fixtures, Clubit vault and donations (part E, migration 0032).
    pub fixtures: crate::club_fixtures::ClubFixtureRows,
    /// The heroes at its Rally of Heroes, by slot (part F, migration 0033).
    pub heroes: Vec<HeroRow>,
}

/// One entry of a club's log (the record's f7 element, FACT the class `FUN_14059e0b0`; the
/// meanings OBSERVED in the 2026-12-05 recording, research3 §3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEntry {
    /// The line's type, 1 to 54 (f1).
    pub kind: u8,
    /// When, Unix ms (f2, sent as a FILETIME).
    pub at_ms: i64,
    /// Who did it, an account id; 0 for none (f3).
    pub actor: i64,
    /// Whom it was done to, an account id; 0 for none (f4).
    pub target: i64,
    /// A count or an amount; -1 for none (f5).
    pub count: i64,
    /// The line's text argument, an install key or text; empty for none (f7, through the log's
    /// string table).
    pub text: String,
    /// A rank, a tier, a level or another small number (f8).
    pub detail: i64,
}

impl LogEntry {
    /// An entry of type `kind` at `at_ms`, every other field at its default.
    #[must_use]
    pub fn new(kind: u8, at_ms: i64) -> Self {
        Self {
            kind,
            at_ms,
            actor: 0,
            target: 0,
            count: -1,
            text: String::new(),
            detail: 0,
        }
    }

    /// It with `actor` its actor (f3).
    #[must_use]
    pub fn by(mut self, actor: AccountId) -> Self {
        self.actor = actor.0;
        self
    }

    /// It with `target` its target (f4).
    #[must_use]
    pub fn on(mut self, target: AccountId) -> Self {
        self.target = target.0;
        self
    }

    /// It with `count` its count (f5).
    #[must_use]
    pub fn count(mut self, count: i64) -> Self {
        self.count = count;
        self
    }

    /// It with `text` its text (f7).
    #[must_use]
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }

    /// It with `detail` its detail (f8).
    #[must_use]
    pub fn detail(mut self, detail: i64) -> Self {
        self.detail = detail;
        self
    }
}

/// A stored log entry: its club and its place in the club's sequence, from 1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogRow {
    /// The club.
    pub club: ClubId,
    /// Its sequence number.
    pub seq: i64,
    /// The entry.
    pub entry: LogEntry,
}

/// A club's experience and level ([`ClubChange::Progress`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProgressRow {
    /// The club.
    pub club: ClubId,
    /// Its experience within its level.
    pub experience: i64,
    /// Its level.
    pub level: i64,
    /// Its experience of the day.
    pub experience_today: i64,
    /// When that day ends, Unix ms.
    pub day_ends: i64,
}

/// A disbanded club the store keeps ([`Clubs::detached`]): its row and what its storage holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetachedClub {
    /// The club's row.
    pub club: ClubRow,
    /// The filled slots of its two chests.
    pub chest_slots: u64,
    /// The filled slots of the community chests placed in its world.
    pub placed_slots: u64,
}

/// What [`Clubs::purge`] deleted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Purged {
    /// The club's world.
    pub world: WorldId,
    /// Its world's block edit rows.
    pub edits: u64,
    /// Its world's placed objects.
    pub objects: u64,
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
    /// Names an account a builder of a zone, or no longer.
    Builder {
        /// The club.
        club: ClubId,
        /// The zone's key.
        zone: u32,
        /// The account.
        account: AccountId,
        /// A builder.
        on: bool,
    },
    /// Sets whether the club pays its fixtures' upkeep itself.
    FixtureAutoPay {
        /// The club.
        club: ClubId,
        /// Pays.
        on: bool,
    },
    /// Sets the club's experience and level.
    Progress(ProgressRow),
    /// Adds an entry to the club's log, keeping its `kept` newest.
    Log {
        /// The entry.
        row: LogRow,
        /// How many entries the club keeps.
        kept: u32,
    },
    /// A write of its fixtures, vault or donations (part E, [`crate::club_fixtures`]).
    Fixture(crate::club_fixtures::FixtureChange),
    /// Sets whether the club opted out of the hub's Club HQ portals.
    HqOptOut {
        /// The club.
        club: ClubId,
        /// Opted out.
        out: bool,
    },
    /// Names the club's world, or gives it the club's name again (`None`).
    WorldName {
        /// The club.
        club: ClubId,
        /// The world's name.
        name: Option<String>,
    },
    /// Gives the club's world a text ID, or takes it away (`None`).
    WorldTextId {
        /// The club.
        club: ClubId,
        /// The text ID, which no other club holds.
        text: Option<String>,
    },
    /// Disbands the club; its row, world and chests stay.
    Disband {
        /// The club.
        club: ClubId,
    },
}

/// The tables of a club's own rows, which a disband empties.
const CHILD_TABLES: [&str; 6] = [
    "club_members",
    "club_ranks",
    "club_blocks",
    "club_zones",
    "club_zone_builders",
    "club_heroes",
];

const CLUB_COLUMNS: &str = "id, name, kind, motd, world_id, created_at, disbanded_at, fixture_auto_pay, \
     experience, level, experience_today, day_ends, hq_opt_out, world_name, world_text_id";

fn club_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ClubRow> {
    Ok(ClubRow {
        id: row.get(0)?,
        name: row.get(1)?,
        kind: row.get(2)?,
        motd: row.get(3)?,
        world: row.get(4)?,
        created_at: row.get::<_, Ts>(5)?.0,
        disbanded_at: row.get::<_, Option<Ts>>(6)?.map(|ts| ts.0),
        fixture_auto_pay: row.get(7)?,
        experience: row.get(8)?,
        level: row.get(9)?,
        experience_today: row.get(10)?,
        day_ends: row.get(11)?,
        hq_opt_out: row.get(12)?,
        world_name: row.get(13)?,
        world_text_id: row.get(14)?,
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
        power_rank: row.get(8)?,
        last_online: row.get(9)?,
    })
}

const MEMBER_SELECT: &str = "SELECT m.club_id, m.account_id, a.display_name, m.rank, m.joined_at, \
     m.join_chat, m.position, m.is_primary, m.power_rank, m.last_online \
     FROM club_members m JOIN accounts a ON a.id = m.account_id";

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

/// A disbanded club's row: [`StoreError::ClubNotFound`] for none, [`StoreError::InvalidInput`]
/// for a live one.
fn detached_club(conn: &Connection, club: ClubId) -> Result<ClubRow> {
    let row = conn
        .query_row(
            &format!("SELECT {CLUB_COLUMNS} FROM clubs WHERE id = ?1"),
            [club],
            club_from_row,
        )
        .optional()?
        .ok_or(StoreError::ClubNotFound(club))?;
    if row.disbanded_at.is_none() {
        return Err(StoreError::InvalidInput(format!("club {club} is live")));
    }
    Ok(row)
}

/// The filled slots of `club`'s two chests, and of the community chests placed in its world.
fn held_slots(conn: &Connection, club: &ClubRow) -> Result<(u64, u64)> {
    let chests: i64 = conn.query_row(
        "SELECT count(*) FROM club_chest_items WHERE club_id = ?1",
        [club.id],
        |row| row.get(0),
    )?;
    let placed: i64 = conn.query_row(
        "SELECT count(*) FROM chest_items WHERE object_id IN
             (SELECT id FROM placed_objects WHERE world_id = ?1)",
        [club.world],
        |row| row.get(0),
    )?;
    let count = |n: i64| u64::try_from(n).unwrap_or_default();
    Ok((count(chests), count(placed)))
}

/// [`Clubs::write`]'s changes in the caller's transaction, which an error must roll back.
fn write_in(
    tx: &Transaction<'_>,
    actor: Actor,
    by: Option<AccountId>,
    changes: &[ClubChange],
) -> Result<()> {
    for change in changes {
        let (club, action, note) = apply(tx, change)?;
        // A log entry and an experience change are play's own record, not audited.
        if !action.is_empty() {
            audit::note(tx, actor, action, &club.audit_target(), &by_note(by, &note))?;
        }
    }
    Ok(())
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
        self.create_with_items(actor, new, (&[], &[]))
    }

    /// [`Clubs::create`] with a gameplay write of the maker's slots ([`crate::Items::write`]:
    /// `filled` and `emptied`) in the same transaction, all or none: the Club Card the club is
    /// made with, taken.
    pub fn create_with_items(
        &mut self,
        actor: Actor,
        new: &NewClub,
        (filled, emptied): (&[ItemRow], &[(u32, u32)]),
    ) -> Result<ClubRecord> {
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
            power_rank: 0,
            last_online: None,
        };
        put_member(&tx, &member)?;
        let note = format!(
            "kind {}, world {world}, by account:{}",
            new.kind, new.creator
        );
        audit::note(&tx, actor, "club.create", &id.audit_target(), &note)?;
        let record = record(&tx, live_club(&tx, id)?)?;
        items::write(&tx, new.creator, filled, emptied, crate::ItemSource::World)?;
        tx.commit()?;
        info!(club = %id, %world, %actor, "club created");
        Ok(record)
    }

    /// Writes `changes` in order in one transaction, each audited as `club.<change>` with `by`,
    /// the account whose request it was (none for an admin's or trvd's own). A change to a club
    /// that is not live refuses the whole list.
    pub fn write(
        &mut self,
        actor: Actor,
        by: Option<AccountId>,
        changes: &[ClubChange],
    ) -> Result<()> {
        let tx = self.store.conn.transaction()?;
        write_in(&tx, actor, by, changes)?;
        tx.commit()?;
        Ok(())
    }

    /// [`Clubs::write`] with a gameplay write of `by`'s slots ([`crate::Items::write`]: `filled`
    /// and `emptied`) in the same transaction, all or none: the Club Rename Tag a rename uses,
    /// taken.
    ///
    /// # Errors
    ///
    /// As [`Clubs::write`]; [`StoreError::InvalidInput`] without `by`.
    pub fn write_with_items(
        &mut self,
        actor: Actor,
        by: Option<AccountId>,
        changes: &[ClubChange],
        (filled, emptied): (&[ItemRow], &[(u32, u32)]),
    ) -> Result<()> {
        let Some(holder) = by else {
            return Err(StoreError::InvalidInput(
                "a club write with items names the account that holds them".into(),
            ));
        };
        let tx = self.store.conn.transaction()?;
        write_in(&tx, actor, by, changes)?;
        items::write(&tx, holder, filled, emptied, crate::ItemSource::World)?;
        tx.commit()?;
        Ok(())
    }

    /// The disbanded clubs the store keeps, by id, each with what its storage holds.
    pub fn detached(&self) -> Result<Vec<DetachedClub>> {
        let conn = &self.store.conn;
        let mut statement = conn.prepare(&format!(
            "SELECT {CLUB_COLUMNS} FROM clubs WHERE disbanded_at IS NOT NULL ORDER BY id"
        ))?;
        let rows = statement
            .query_map([], club_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|club| {
                let (chest_slots, placed_slots) = held_slots(conn, &club)?;
                Ok(DetachedClub {
                    club,
                    chest_slots,
                    placed_slots,
                })
            })
            .collect()
    }

    /// Brings the disbanded `club` back, `master` its Master, joined at `joined_at` (Unix
    /// seconds), its primary club when it has none, last in its order; its world, its chests and
    /// its name as they were, its ranks, zones and blocks the defaults. Audited as `club.restore`.
    /// Returns the club whole.
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidInput`] for a live club, [`StoreError::ClubNameTaken`] when a live
    /// club holds its name now, [`StoreError::AccountNotFound`]; nothing changes then.
    pub fn restore(
        &mut self,
        actor: Actor,
        club: ClubId,
        master: AccountId,
        joined_at: i64,
    ) -> Result<ClubRecord> {
        let joined = unix(joined_at)?;
        let tx = self.store.conn.transaction()?;
        accounts::ensure_exists(&tx, master)?;
        let row = detached_club(&tx, club)?;
        let revived = tx.execute("UPDATE clubs SET disbanded_at = NULL WHERE id = ?1", [club]);
        match revived {
            Err(error) if is_unique_violation(&error) => return Err(StoreError::ClubNameTaken),
            other => other?,
        };
        let (primary, position): (bool, i64) = tx.query_row(
            "SELECT NOT EXISTS (SELECT 1 FROM club_members m JOIN clubs c ON c.id = m.club_id
                                WHERE m.account_id = ?1 AND m.is_primary = 1 AND c.disbanded_at IS NULL),
                    coalesce((SELECT max(m.position) + 1 FROM club_members m JOIN clubs c ON c.id = m.club_id
                              WHERE m.account_id = ?1 AND c.disbanded_at IS NULL), 0)",
            [master],
            |found| Ok((found.get(0)?, found.get(1)?)),
        )?;
        let member = MemberRow {
            club,
            account: master,
            name: None,
            rank: 8,
            joined_at: joined.0.unix_timestamp(),
            join_chat: true,
            position,
            primary,
            power_rank: 0,
            last_online: None,
        };
        put_member(&tx, &member)?;
        let note = format!("world {}, master account:{master}", row.world);
        audit::note(&tx, actor, "club.restore", &club.audit_target(), &note)?;
        let record = record(&tx, live_club(&tx, club)?)?;
        tx.commit()?;
        info!(%club, %actor, "club restored");
        Ok(record)
    }

    /// Deletes the disbanded `club` for good: its row and its world with every row of the world's
    /// own (its edits, placed objects, protected areas, placed dungeons and killed residents), in
    /// one transaction. Audited as `club.purge`.
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidInput`] for a live club, and for one whose chests, or a community
    /// chest placed in its world, hold an item: no item is ever destroyed. Nothing changes then.
    pub fn purge(&mut self, actor: Actor, club: ClubId) -> Result<Purged> {
        let tx = self.store.conn.transaction()?;
        let row = detached_club(&tx, club)?;
        let (chest_slots, placed_slots) = held_slots(&tx, &row)?;
        if chest_slots + placed_slots > 0 {
            return Err(StoreError::InvalidInput(format!(
                "club {club}'s storage holds {} filled slots; it is kept",
                chest_slots + placed_slots
            )));
        }
        let world = row.world;
        let count = |sql: &str| -> Result<u64> {
            let n: i64 = tx.query_row(sql, [world], |found| found.get(0))?;
            Ok(u64::try_from(n).unwrap_or_default())
        };
        let purged = Purged {
            world,
            edits: count("SELECT count(*) FROM chunk_edits WHERE world_id = ?1")?,
            objects: count("SELECT count(*) FROM placed_objects WHERE world_id = ?1")?,
        };
        for table in CHILD_TABLES {
            tx.execute(&format!("DELETE FROM {table} WHERE club_id = ?1"), [club])?;
        }
        tx.execute("DELETE FROM club_chest_items WHERE club_id = ?1", [club])?;
        tx.execute("DELETE FROM club_log WHERE club_id = ?1", [club])?;
        for table in crate::club_fixtures::FIXTURE_TABLES {
            tx.execute(&format!("DELETE FROM {table} WHERE club_id = ?1"), [club])?;
        }
        tx.execute("DELETE FROM clubs WHERE id = ?1", [club])?;
        for table in [
            "placed_objects",
            "chunk_edits",
            "protected_areas",
            "world_dungeons",
            "world_terraforms",
            "world_garden",
            "dead_residents",
        ] {
            tx.execute(&format!("DELETE FROM {table} WHERE world_id = ?1"), [world])?;
        }
        tx.execute(
            "DELETE FROM worlds WHERE id = ?1 AND kind IN ('club', 'vault_club')",
            [world],
        )?;
        let note = format!(
            "world {world}, {} edits, {} objects",
            purged.edits, purged.objects
        );
        audit::note(&tx, actor, "club.purge", &club.audit_target(), &note)?;
        tx.commit()?;
        info!(%club, %actor, "club purged");
        Ok(purged)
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

    /// Every live club whole, by id (what trvd's club book loads at startup).
    pub fn live(&self) -> Result<Vec<ClubRecord>> {
        let conn = &self.store.conn;
        self.list()?
            .into_iter()
            .map(|club| record(conn, club))
            .collect()
    }

    /// Puts `hero` at its club's Hero Rally Point, in place of the one there: a gameplay write,
    /// not audited. Refused for a club that is not live.
    pub fn put_hero(&mut self, hero: &HeroRow) -> Result<()> {
        let tx = self.store.conn.transaction()?;
        live_club(&tx, hero.club)?;
        tx.execute(
            "INSERT INTO club_heroes (club_id, slot, prefab, rolled_at, summoned_at, stay_s, summoner)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (club_id, slot) DO UPDATE SET prefab = excluded.prefab,
                 rolled_at = excluded.rolled_at, summoned_at = excluded.summoned_at,
                 stay_s = excluded.stay_s, summoner = excluded.summoner",
            params![
                hero.club,
                hero.slot,
                hero.prefab,
                hero.rolled_at,
                hero.summoned_at,
                hero.stay_s,
                hero.summoner,
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Takes the hero at `club`'s Hero Rally Point `slot` away, a gameplay write; none there is no
    /// error.
    pub fn remove_hero(&mut self, club: ClubId, slot: u8) -> Result<()> {
        self.store.conn.execute(
            "DELETE FROM club_heroes WHERE club_id = ?1 AND slot = ?2",
            params![club, slot],
        )?;
        Ok(())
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

    /// Every account's [`ClubAccount`], by id.
    pub fn accounts(&self) -> Result<Vec<ClubAccount>> {
        let mut statement = self
            .store
            .conn
            .prepare("SELECT account_id, primary_at FROM club_accounts ORDER BY account_id")?;
        let rows = statement
            .query_map([], |row| {
                Ok(ClubAccount {
                    account: row.get(0)?,
                    primary_at: row.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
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

    /// Notes what was seen of `account` in every live club it holds a place in: its power rank, and
    /// when it was last online (Unix ms), each left as it is when `None`. Not audited: presence,
    /// not a change of the club.
    pub fn seen(
        &mut self,
        account: AccountId,
        power_rank: Option<i64>,
        last_online: Option<i64>,
    ) -> Result<()> {
        self.store.conn.execute(
            "UPDATE club_members SET power_rank = coalesce(?2, power_rank),
                 last_online = coalesce(?3, last_online)
             WHERE account_id = ?1
               AND club_id IN (SELECT id FROM clubs WHERE disbanded_at IS NULL)",
            params![account, power_rank, last_online],
        )?;
        Ok(())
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
        "SELECT club_id, zone, mask, damageable, by_account FROM club_zones WHERE club_id = ?1 ORDER BY zone",
    )?;
    let zones = zones
        .query_map([id], |row| {
            Ok(ZoneRow {
                club: row.get(0)?,
                zone: row.get(1)?,
                mask: row.get(2)?,
                damageable: row.get(3)?,
                by_account: row.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut builders = conn.prepare_cached(
        "SELECT zone, account_id FROM club_zone_builders WHERE club_id = ?1 ORDER BY zone, account_id",
    )?;
    let builders = builders
        .query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut log = conn.prepare_cached(
        "SELECT seq, kind, at_ms, actor, target, count, text, detail FROM club_log
         WHERE club_id = ?1 ORDER BY seq",
    )?;
    let log = log
        .query_map([id], |row| {
            Ok(LogRow {
                club: id,
                seq: row.get(0)?,
                entry: LogEntry {
                    kind: row.get(1)?,
                    at_ms: row.get(2)?,
                    actor: row.get(3)?,
                    target: row.get(4)?,
                    count: row.get(5)?,
                    text: row.get(6)?,
                    detail: row.get(7)?,
                },
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut log_names = conn.prepare_cached(
        "SELECT a.id, a.display_name FROM accounts a WHERE a.id IN
             (SELECT actor FROM club_log WHERE club_id = ?1 UNION SELECT target FROM club_log WHERE club_id = ?1)
         ORDER BY a.id",
    )?;
    let log_names = log_names
        .query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let fixtures = crate::club_fixtures::rows(conn, id)?;
    let mut heroes = conn.prepare_cached(
        "SELECT club_id, slot, prefab, rolled_at, summoned_at, stay_s, summoner FROM club_heroes
         WHERE club_id = ?1 ORDER BY slot",
    )?;
    let heroes = heroes
        .query_map([id], |row| {
            Ok(HeroRow {
                club: row.get(0)?,
                slot: row.get(1)?,
                prefab: row.get(2)?,
                rolled_at: row.get(3)?,
                summoned_at: row.get(4)?,
                stay_s: row.get(5)?,
                summoner: row.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(ClubRecord {
        club,
        members,
        ranks,
        blocked,
        zones,
        builders,
        log,
        log_names,
        fixtures,
        heroes,
    })
}

fn put_member(tx: &Transaction<'_>, member: &MemberRow) -> Result<()> {
    tx.execute(
        "INSERT INTO club_members (club_id, account_id, rank, joined_at, join_chat, position, is_primary,
             power_rank, last_online)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT (club_id, account_id) DO UPDATE SET rank = excluded.rank,
             joined_at = excluded.joined_at, join_chat = excluded.join_chat,
             position = excluded.position, is_primary = excluded.is_primary,
             power_rank = excluded.power_rank, last_online = excluded.last_online",
        params![
            member.club,
            member.account,
            member.rank,
            unix(member.joined_at)?,
            member.join_chat,
            member.position,
            member.primary,
            member.power_rank,
            member.last_online
        ],
    )?;
    Ok(())
}

/// Writes one change: its club, audit action and note.
fn apply(tx: &Transaction<'_>, change: &ClubChange) -> Result<(ClubId, &'static str, String)> {
    let done = match change {
        ClubChange::Member(member) => {
            live_club(tx, member.club)?;
            let was: Option<bool> = tx
                .query_row(
                    "SELECT is_primary FROM club_members WHERE club_id = ?1 AND account_id = ?2",
                    params![member.club, member.account],
                    |row| row.get(0),
                )
                .optional()?;
            if was.unwrap_or(false) != member.primary {
                tx.execute(
                    "INSERT INTO club_accounts (account_id, primary_at) VALUES (?1, ?2)
                     ON CONFLICT (account_id) DO UPDATE SET primary_at = excluded.primary_at",
                    params![member.account, ts::now().unix_timestamp()],
                )?;
            }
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
                "INSERT INTO club_zones (club_id, zone, mask, damageable, by_account)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (club_id, zone) DO UPDATE SET mask = excluded.mask,
                     damageable = excluded.damageable, by_account = excluded.by_account",
                params![
                    zone.club,
                    zone.zone,
                    zone.mask,
                    zone.damageable,
                    zone.by_account
                ],
            )?;
            let note = format!(
                "zone {:#x} mask {:#x} damageable {} by account {}",
                zone.zone, zone.mask, zone.damageable, zone.by_account
            );
            (zone.club, "club.zone", note)
        }
        ClubChange::Builder {
            club,
            zone,
            account,
            on,
        } => {
            live_club(tx, *club)?;
            if *on {
                tx.execute(
                    "INSERT INTO club_zone_builders (club_id, zone, account_id) VALUES (?1, ?2, ?3)
                     ON CONFLICT DO NOTHING",
                    params![club, zone, account],
                )?;
            } else {
                tx.execute(
                    "DELETE FROM club_zone_builders WHERE club_id = ?1 AND zone = ?2 AND account_id = ?3",
                    params![club, zone, account],
                )?;
            }
            let note = format!("zone {zone:#x} account:{account} builder {on}");
            (*club, "club.zone_builder", note)
        }
        ClubChange::FixtureAutoPay { club, on } => {
            live_club(tx, *club)?;
            tx.execute(
                "UPDATE clubs SET fixture_auto_pay = ?1 WHERE id = ?2",
                params![on, club],
            )?;
            (*club, "club.fixture_auto_pay", format!("{on}"))
        }
        ClubChange::Progress(progress) => {
            live_club(tx, progress.club)?;
            tx.execute(
                "UPDATE clubs SET experience = ?1, level = ?2, experience_today = ?3, day_ends = ?4
                 WHERE id = ?5",
                params![
                    progress.experience,
                    progress.level,
                    progress.experience_today,
                    progress.day_ends,
                    progress.club
                ],
            )?;
            (progress.club, "", String::new())
        }
        ClubChange::Log { row, kept } => {
            live_club(tx, row.club)?;
            let entry = &row.entry;
            tx.execute(
                "INSERT INTO club_log (club_id, seq, kind, at_ms, actor, target, count, text, detail)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    row.club,
                    row.seq,
                    entry.kind,
                    entry.at_ms,
                    entry.actor,
                    entry.target,
                    entry.count,
                    entry.text,
                    entry.detail
                ],
            )?;
            tx.execute(
                "DELETE FROM club_log WHERE club_id = ?1 AND seq <= ?2",
                params![row.club, row.seq - i64::from(*kept)],
            )?;
            (row.club, "", String::new())
        }
        ClubChange::Fixture(change) => {
            live_club(tx, change.club())?;
            crate::club_fixtures::apply(tx, change)?
        }
        ClubChange::HqOptOut { club, out } => {
            live_club(tx, *club)?;
            tx.execute(
                "UPDATE clubs SET hq_opt_out = ?1 WHERE id = ?2",
                params![out, club],
            )?;
            (*club, "club.hq_opt_out", format!("{out}"))
        }
        ClubChange::WorldName { club, name } => {
            if let Some(name) = name {
                check_name(name)?;
            }
            live_club(tx, *club)?;
            tx.execute(
                "UPDATE clubs SET world_name = ?1 WHERE id = ?2",
                params![name, club],
            )?;
            (*club, "club.world_name", String::new())
        }
        ClubChange::WorldTextId { club, text } => {
            if let Some(text) = text {
                check_name(text)?;
            }
            live_club(tx, *club)?;
            let set = tx.execute(
                "UPDATE clubs SET world_text_id = ?1 WHERE id = ?2",
                params![text, club],
            );
            match set {
                Err(error) if is_unique_violation(&error) => {
                    return Err(StoreError::ClubNameTaken);
                }
                other => other?,
            };
            (*club, "club.world_text_id", String::new())
        }
        ClubChange::Disband { club } => {
            let row = live_club(tx, *club)?;
            // Its world's text ID goes with it, free for a live club (migration 46).
            tx.execute(
                "UPDATE clubs SET disbanded_at = ?1, world_text_id = NULL WHERE id = ?2",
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
        let path = dir.path().join("trvd.db");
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
                power_rank: 0,
                last_online: None,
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
                by_account: true,
            };
            let builder = ClubChange::Builder {
                club,
                zone: 0xFFFF_0001,
                account: b,
                on: true,
            };
            let changes = [
                ClubChange::Member(member),
                ClubChange::Rank(rank),
                ClubChange::Zone(zone),
                builder,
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
                record.zones[0].damageable,
                record.zones[0].by_account
            ),
            (0xFFFF_0001, 0x8000_0000, false, true)
        );
        assert_eq!(record.builders, [(0xFFFF_0001, b)]);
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
    }
}
