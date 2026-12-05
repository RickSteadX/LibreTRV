//! The club log, the record's f7, and the member and rank events of a club's last change, its f5
//! and f12.
//!
//! An entry ([`LogEntry`], stored by libretrv-store) is `{1 type, 2 time, 3 actor, 4 target, 5
//! count, 7 text, 8 detail}` (FACT the class, visitor `FUN_14059e0b0`; OBSERVED the meanings, the
//! 2026-12-05 recording, research3 §3). Each club numbers its entries from 1 ([`ClubLog::next`]);
//! the store keeps the newest `log.kept` and the record carries the newest `log.shown`
//! (data/clubs.yaml). The texts are `$ClubLogLine_*` (FACT the install), which the client fills from
//! the entry: an actor or target from the members, else from the log's own names.
//!
//! The log API, for every part of trvd that logs:
//! - in a plan of the club service: [`Book::log`] (`plan`, club, entry);
//! - outside one: [`Book::plan_log`], a plan of entries alone, which the club service writes and
//!   tells as any other (libretrvd `clubs::log`, or a world host's `club_log`);
//! - an entry: `LogKind::X.at(now_ms)`, then [`LogEntry::by`], [`LogEntry::on`],
//!   [`LogEntry::count`], [`LogEntry::text`] and [`LogEntry::detail`] as its line needs.
//!
//! What trvd's own requests log (OBSERVED where research3 §3 saw the type, INFERRED the fields of
//! the rest from the line's arguments, ours the zone's text):
//!
//! | Request | Type | Fields |
//! |---|---|---|
//! | create | 1 Created, 6 MemberAdded | 6: actor the maker |
//! | invite | 5 MemberInvited | actor, target the invitee |
//! | accept | 6 MemberAdded | actor the joiner |
//! | leave | 7 MemberLeft | actor the leaver |
//! | kick | 8 MemberKicked | actor, target |
//! | promote, demote | 9 MemberPromoted, 10 MemberDemoted | actor, target |
//! | rename | 2 NameChanged | actor, text the new name |
//! | MOTD | 4 MotdChanged | actor |
//! | a rank's permission granted, taken | 21, 22 | actor, count the permission, detail the rank |
//! | a rank's permissions reset | 23 | actor, detail the rank |
//! | a rank named | 24 | actor, text the name, detail the rank |
//! | a zone's level | 51 expert, 52 standard, 53 basic, 54 nobody | actor, text the zone's centre "x, 0, z" |
//! | a zone's restriction type, damage, builder | 25, 27, 26 | actor, text the zone, detail the new value; 26 target the builder |
//! | a level reached | 32 ClubLevelChanged | detail the level |
//! | a chest move | 14, 15 (club chest), 16, 17 (officer chest) | actor, count, text the item's name key |
//!
//! The record's f5 holds the member events of the club's last change, `{0 kind, 1 account, 2 name,
//! 3 rank}`: kind 1 an invite (rank 1), kind 2 a join or the club's making (the rank it joined
//! with); its f12 the rank permission events, `{0 rank, 1 permission or -1 for all, 2 kind}`: 0
//! added, 1 removed, 2 reset, a reset listing as 1 each permission it took away. Both are keyed by
//! a count that only goes up, and the next change clears them (OBSERVED 5 each).

use std::collections::{BTreeMap, VecDeque};

pub use libretrv_store::LogEntry;
use libretrv_store::{AccountId, ClubChange, LogRow};

use super::{Book, ClubId, ClubRefusal, Plan, Rank, zone_masks};

/// A log line's type, the client's 1 to 54 (FACT `FUN_14059bdb0` and the `$ClubLogLine_*` keys;
/// 14 to 17 the chest lines, FACT `FUN_14059af90`; 19 and 20 by their keys' order, INFERRED).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
#[allow(missing_docs)]
pub enum LogKind {
    Created = 1,
    NameChanged = 2,
    WorldNameChanged = 3,
    MotdChanged = 4,
    MemberInvited = 5,
    MemberAdded = 6,
    MemberLeft = 7,
    MemberKicked = 8,
    MemberPromoted = 9,
    MemberDemoted = 10,
    WorldTerraformed = 11,
    BlocksDestroyed = 12,
    BlocksPlaced = 13,
    ChestItemAdded = 14,
    ChestItemRemoved = 15,
    OfficerChestItemAdded = 16,
    OfficerChestItemRemoved = 17,
    WorldTextIdChanged = 18,
    SpecialBlockDestroyed = 19,
    SpecialBlockCreated = 20,
    RankPermissionsAdded = 21,
    RankPermissionsRemoved = 22,
    RankPermissionsReset = 23,
    RankNameChanged = 24,
    ZoneRestrictionTypeChanged = 25,
    ZonePlayerWhitelistChanged = 26,
    ZoneDamageableChanged = 27,
    FixturePurchased = 28,
    FixtureAdded = 29,
    FixtureRemoved = 30,
    FixturePaidUpkeep = 31,
    ClubLevelChanged = 32,
    NpcAdded = 33,
    NpcRemoved = 34,
    NpcChanged = 35,
    ClubCurrencyDonated = 36,
    OptOutOfClubHq = 37,
    OptInToClubHq = 38,
    GeneratedItemIntoClubVault = 39,
    GeneratedItemIntoClubFixture = 40,
    GeneratedItemIntoCommunityChest = 41,
    GeneratedItemIntoOfficerChest = 42,
    GeneratedItemIntoClubChest = 43,
    FixtureAutopayEnabled = 44,
    FixtureAutopayDisabled = 45,
    GardenDestructionCommon = 46,
    GardenDestructionRare = 47,
    GardenHarvestCommon = 48,
    GardenHarvestRare = 49,
    GardenUpkeep = 50,
    ZoneRestrictHigh = 51,
    ZoneRestrictMedium = 52,
    ZoneRestrictLow = 53,
    ZoneRestrictNobody = 54,
}

impl LogKind {
    /// Its type number.
    #[must_use]
    pub const fn id(self) -> u8 {
        self as u8
    }

    /// An entry of this type at `at_ms` (Unix ms), every field else at its default.
    #[must_use]
    pub fn at(self, at_ms: i64) -> LogEntry {
        LogEntry::new(self.id(), at_ms)
    }

    /// The type a zone's new `mask` logs ([`zone_masks`]).
    #[must_use]
    pub const fn of_mask(mask: u32) -> Self {
        match mask {
            zone_masks::EXPERT => Self::ZoneRestrictHigh,
            zone_masks::BASIC => Self::ZoneRestrictLow,
            zone_masks::NOBODY => Self::ZoneRestrictNobody,
            _ => Self::ZoneRestrictMedium,
        }
    }
}

/// A club's log as the book holds it: the newest entries by sequence, the next sequence number,
/// and the names of the accounts it names that are not members (the record's f7.f3).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClubLog {
    /// The entries the store keeps, oldest first, each with its sequence number.
    pub entries: VecDeque<(i64, LogEntry)>,
    /// The next entry's sequence number, from 1.
    pub next: i64,
    /// The display names of the accounts the entries name, as last known; `None` for one
    /// without (the client is shown `Player<id>`).
    pub names: BTreeMap<AccountId, Option<String>>,
}

impl ClubLog {
    /// The log of stored `rows` (by sequence) and the names of the accounts they name.
    pub(crate) fn of_rows(rows: Vec<LogRow>, names: Vec<(AccountId, Option<String>)>) -> Self {
        let next = rows.last().map_or(1, |row| row.seq + 1);
        Self {
            entries: rows.into_iter().map(|row| (row.seq, row.entry)).collect(),
            next,
            names: names.into_iter().collect(),
        }
    }

    /// Takes in the entry `seq`, keeping the newest `kept`.
    pub(crate) fn push(&mut self, seq: i64, entry: LogEntry, kept: u32) {
        self.next = self.next.max(seq + 1);
        self.entries.push_back((seq, entry));
        while self.entries.len() > kept as usize {
            self.entries.pop_front();
        }
    }

    /// The newest `most` entries, oldest first: what the record carries.
    pub fn shown(&self, most: usize) -> impl Iterator<Item = &(i64, LogEntry)> {
        self.entries
            .iter()
            .skip(self.entries.len().saturating_sub(most))
    }
}

/// A member event of the record's f5 (module docs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberEvent {
    /// 1 an invite, 2 a join or the club's making.
    pub kind: i64,
    /// The member's account.
    pub account: AccountId,
    /// Its display name, `None` for one without.
    pub name: Option<String>,
    /// Its rank.
    pub rank: Rank,
}

impl MemberEvent {
    /// An invite of `account`.
    pub(crate) const INVITED: i64 = 1;
    /// A join, or the club's making.
    pub(crate) const JOINED: i64 = 2;
}

/// A rank permission event of the record's f12 (module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RankEvent {
    /// The rank.
    pub rank: u8,
    /// The permission's id, -1 for all.
    pub permission: i64,
    /// 0 added, 1 removed, 2 reset.
    pub kind: i64,
}

impl RankEvent {
    pub(crate) const ADDED: i64 = 0;
    pub(crate) const REMOVED: i64 = 1;
    pub(crate) const RESET: i64 = 2;
}

/// The events of a club's last change (the record's f5 and f12), each keyed by its count, which
/// only goes up (from 1 at trvd's start, ours).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Recent {
    /// The member events, by key.
    pub members: Vec<(u64, MemberEvent)>,
    /// The rank permission events, by key.
    pub ranks: Vec<(u64, RankEvent)>,
    counts: (u64, u64),
}

impl Recent {
    /// The events of a new change in place of the last's.
    pub(crate) fn replace(&mut self, members: &[MemberEvent], ranks: &[RankEvent]) {
        let (member_count, rank_count) = &mut self.counts;
        let keyed = |count: &mut u64| {
            *count += 1;
            *count
        };
        self.members = (members.iter())
            .map(|event| (keyed(member_count), event.clone()))
            .collect();
        self.ranks = (ranks.iter())
            .map(|event| (keyed(rank_count), *event))
            .collect();
    }
}

/// The text a zone's entry names it by: the centre of its hex in a template 2 club world, "x, 0,
/// z" (ours: OBSERVED an "x, y, z" block position, of what UNKNOWN).
pub(crate) fn zone_text(key: u32) -> String {
    let hex = crate::zones::Hex::from_key(key);
    let [x, z] = hex.centre([crate::club_world::HEX; 2]);
    format!("{}, 0, {}", x.floor() as i64, z.floor() as i64)
}

impl Book {
    /// Adds `entry` to `club`'s log in `plan` (module docs): its sequence number the club's next
    /// after those `plan` adds already; the club's state told with the plan.
    pub fn log(&self, plan: &mut Plan, club: ClubId, entry: LogEntry) {
        let change = self.log_change(&plan.changes, club, entry);
        plan.changes.push(change);
        plan.touched.insert(club);
    }

    /// The change that adds `entry` to `club`'s log after the club's entries and those `changes`
    /// already add: [`Book::log`] for a list of changes outside a [`Plan`] (part E's auto-pay).
    #[must_use]
    pub fn log_change(&self, changes: &[ClubChange], club: ClubId, entry: LogEntry) -> ClubChange {
        let planned = (changes.iter())
            .filter(|change| matches!(change, ClubChange::Log { row, .. } if row.club == club))
            .count();
        let next = self.club(club).map_or(1, |found| found.log.next);
        let seq = next + i64::try_from(planned).unwrap_or(i64::MAX);
        let row = LogRow { club, seq, entry };
        let kept = self.data.log.kept;
        ClubChange::Log { row, kept }
    }

    /// A plan of `entries` in `club`'s log alone, at `now` (Unix seconds): the log API for what
    /// a club's plan does not make (module docs).
    ///
    /// # Errors
    ///
    /// [`ClubRefusal::NoSuchClub`] for no live club.
    pub fn plan_log(
        &self,
        club: ClubId,
        entries: impl IntoIterator<Item = LogEntry>,
        now: i64,
    ) -> Result<Plan, ClubRefusal> {
        self.live(club)?;
        let mut plan = Plan {
            at: now,
            ..Plan::default()
        };
        for entry in entries {
            self.log(&mut plan, club, entry);
        }
        Ok(plan)
    }

    /// What a new club's log and events show of its making by `creator` at `now` (Unix seconds):
    /// 1 Created, then 6 MemberAdded, and the maker's join at rank 8 (OBSERVED, two new clubs).
    ///
    /// # Errors
    ///
    /// [`ClubRefusal::NoSuchClub`] for no live club.
    pub fn plan_created(
        &self,
        club: ClubId,
        creator: AccountId,
        now: i64,
    ) -> Result<Plan, ClubRefusal> {
        let at = now.saturating_mul(1_000);
        let mut plan = self.plan_log(
            club,
            [
                LogKind::Created.at(at),
                LogKind::MemberAdded.at(at).by(creator),
            ],
            now,
        )?;
        let name = (self.club(club))
            .and_then(|found| found.members.get(&creator))
            .and_then(|member| member.name.clone());
        let joined = MemberEvent {
            kind: MemberEvent::JOINED,
            account: creator,
            name,
            rank: Rank::MASTER,
        };
        plan.member_event(club, joined);
        Ok(plan)
    }
}

impl Plan {
    /// Shows `event` in `club`'s f5 with this plan's state.
    pub(crate) fn member_event(&mut self, club: ClubId, event: MemberEvent) {
        self.events.entry(club).or_default().0.push(event);
    }

    /// Shows `event` in `club`'s f12 with this plan's state.
    pub(crate) fn rank_event(&mut self, club: ClubId, event: RankEvent) {
        self.events.entry(club).or_default().1.push(event);
    }
}
