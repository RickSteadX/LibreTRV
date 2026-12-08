//! Clubs' rules: who may do what in a club, and
//! what each request changes. Pure: trvd's club service asks [`Book::plan`], writes the plan's
//! [`ClubChange`]s to the store in one transaction, then [`Book::apply`]s it and tells the clients.
//! The clock comes in as an argument (Unix seconds).
//!
//! Ranks are the exe's `KClubRank` ([`Rank`], FACT `0x141351E20`) and permissions its
//! `KClubRankPermissions` ([`Permission`], FACT `0x141361E00`). The client counts a rank above
//! Initiate (2) as a member (FACT `FUN_140590c70`) and an invite is a member of rank 1 (FACT
//! `FUN_140232c70`). Each rank's default permissions are data/clubs.yaml's ([`ClubData`]; the files
//! hold none), the official lists and their order (OBSERVED, 4 clubs of the 2026-12-05 capture).
//!
//! Members are keyed by trvd's local [`AccountId`], the very id trvd sends as the entity's
//! social id (0x00 s1 f3), never the Glyph account id: the client drops every club whose members
//! hold no key equal to its own player's id (FACT `FUN_1402357c0`; which id the client keeps
//! there is INFERRED).
//!
//! The rules trvd makes (ours unless marked), as [`Book::plan`] applies them:
//!
//! | Request | Needs | Refused with |
//! |---|---|---|
//! | create | a card of the type (`/club new` takes the bag's first), a name of 1 to `name_most` of `[A-Za-z0-9 ]` (FACT the card's prompt), free without case (no other club's name or world text ID); at most `clubs_most` clubs, a primary one for the last (FACT the install's text) | `NoCard`, `BadName`, `NameTaken`, `TooManyClubs`, `NeedPrimary` |
//! | invite | Invite; the player online, not in the club, not blocked; room in the club; the player under `clubs_most` (a primary one for its last); `invite_cooldown_s` since the last invite | `NoPermission`, `TargetNotFound`, `TargetOffline`, `AlreadyMember`, `AlreadyInvited`, `Blocked`, `ClubFull`, `TargetTooManyClubs`, `TargetNeedsPrimary`, `Cooldown` |
//! | accept, decline | an invite; a primary club to accept the last | `NotInvited`, `NeedPrimary` |
//! | leave | a place in the club; a Master's goes to the highest member holding PresidentialCandidate, else the highest member, the earliest joined first; the last member's disbands | `NotMember` |
//! | kick | Kick (an invite: Invite or Kick), the target below the actor | `NoPermission`, `RankTooLow`, `TargetNotMember` |
//! | promote, demote, set rank | Promote or Demote, the target and its new rank below the actor (a Master's promotion to Master hands the club over, the old Master Leader), a demotion to `demote_floor` at the lowest | `NoPermission`, `RankTooLow`, `BadRank`, `AlreadyRank` |
//! | disband, rename | the Master | `NoPermission`, `BadName`, `NameTaken` |
//! | MOTD | EditMOTD; cut to `motd_most` characters | `NoPermission` |
//! | rank permissions, rank names | EditPermissions, a rank below the actor's (a reset by the Master its own too, OBSERVED), a named permission | `NoPermission`, `RankTooLow`, `BadRank`, `BadPermission`, `BadName` |
//! | primary | a member's own club; none only below `clubs_most`; `primary_cooldown_s` between changes (WIKI 24 h, kept over a restart) | `NotMember`, `AlreadyPrimary`, `NeedPrimary`, `PrimaryCooldown` |
//! | order, join chat | a place in the club | `NotMember` |
//! | block, unblock | Blocklist; never a player in the club (FACT the install's text), not twice; an unblock only of a blocked player | `NoPermission`, `CantBlockMember`, `AlreadyBlocked`, `NotBlocked` |
//! | Club HQ opt-out, in | AccessControl (FACT the install's text) | `NoPermission` |
//! | Club HQ status | a place in the club | `NotMember` |
//! | rename the world (`/renameworld`) | Terraform (FACT the install's text), standing in the club's world, a name by the club name's rule | `NoPermission`, `NotClubWorld`, `BadName` |
//! | world text ID (`SetWorldTextId`) | Terraform; a name by the club name's rule, free as a club's name is; an empty one takes it away | `NoPermission`, `BadName`, `NameTaken` |
//! | AWOL President ([`Book::plan_awol`], no request) | the Master offline `president_awol_s` (WIKI 30 days); a member holding PresidentialCandidate seen within that time, the highest rank, then the earliest joined, takes over, the old Master Leader | - |
//! | restrict a zone, make it damageable or not | AccessControl; never in a vault club's world; a zone of its world's ([`crate::club_world::holds_zone`]), a restriction one of the client's four masks ([`zone_masks`]) | `NoPermission`, `BadPermission` |
//! | restrict a zone by account or by rank, name a builder of it | as a zone above; a builder holds a place in the club | `NoPermission`, `BadPermission`, `TargetNotMember` |
//! | fixture auto-pay | FixturePurchaseUpgrade (INFERRED) | `NoPermission` |
//! | enter its world ([`Book::admits`]) | not blocked (FACT the install's Blocklist tooltip); in a vault club's world, a member; room: `world.capacity` players, `members_over` more for a member (WIKI 60 and ten) | `Blocked`, `NotMember`, `WorldFull` |
//!
//! A visitor, an account with no place in the club, enters a club's world, not a vault club's,
//! under rank 0 and holds no permission there: the client counts it no member, gives it rank 0
//! and no permission (FACT `FUN_140590540`, `FUN_140590ac0`) and drops the record of a club its
//! account is not in (FACT `FUN_1402357c0`), so it builds, bombs, terraforms and opens a club
//! chest nowhere in that world (WIKI: visitors visit, but neither build nor open Club Chests).
//! Invites and Initiates enter likewise, under their ranks' permissions.
//!
//! A plan's answers ([`Plan::lines`]) are install keys with their arguments, which the client
//! fills in itself. [`Ask::in_world`] says where they go: world notices for a Club Card's, the
//! permission grid's and a zone's (OBSERVED, the 2026-12-05 capture), `#INFO` lines on the AS for
//! the rest.
//!
//! Building in a club's world ([`Book::builds`]) is the client's own policy
//! (FACT `FUN_1407ce160`, `FUN_14058f510`): in a zone restricted by rank the rank's [`build_mask`]
//! AND the zone's mask must not be 0, in one restricted by account the account must be a builder
//! the club named, and any damage but mining's (3) and a placement's (31) also needs Bomb and a
//! damageable zone (INFERRED that trvd's destroyers' hits are such damage). A zone is a hex of the
//! world's zone grid ([`crate::zones::Hex::key`]); one the club never changed is open to standard
//! ranks and damageable ([`Zone::DEFAULT`]). A vault club's world takes no edit: each of its zones
//! is [`zone_masks::NOBODY`].

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, RwLock};

mod log;
mod xp;

pub use log::{ClubLog, LogEntry, LogKind, MemberEvent, RankEvent, Recent};
pub use xp::{ClubExperience, Progress};

pub use libretrv_content::tables::ClubType;
use libretrv_content::tables::MINING_DAMAGE_TYPE as MINING_DAMAGE;
pub use libretrv_store::ClubId;
use libretrv_store::{
    AccountId, ClubChange, ClubRecord, MemberRow, NewClub, RankRow, Store, StoreError, WorldId,
    ZoneRow,
};
use serde::Deserialize;

use crate::data::DataError;
use crate::guard::PLACE_DAMAGE_TYPE as PLACE_DAMAGE;
use crate::worlds::Biome;

/// The one club book of a server, shared by the club service and every world thread (which hold
/// the read lock only for a lookup).
pub type SharedClubs = Arc<RwLock<Book>>;

/// A club rank, `KClubRank` 0 to 8 (FACT `0x141351E20`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Rank(u8);

impl Rank {
    /// 0: not in the club.
    pub const NONMEMBER: Self = Self(0);
    /// 1: invited.
    pub const INVITED: Self = Self(1);
    /// 2: Initiate, which the client does not count a member.
    pub const INITIATE: Self = Self(2);
    /// 3: Member.
    pub const MEMBER: Self = Self(3);
    /// 4: Captain.
    pub const CAPTAIN: Self = Self(4);
    /// 5: Manager, shown "Enforcer".
    pub const MANAGER: Self = Self(5);
    /// 6: Officer.
    pub const OFFICER: Self = Self(6);
    /// 7: Leader, shown "VP".
    pub const LEADER: Self = Self(7);
    /// 8: Master, shown "President".
    pub const MASTER: Self = Self(8);

    /// The rank of value `value`, `None` above 8.
    #[must_use]
    pub const fn new(value: u8) -> Option<Self> {
        if value <= 8 { Some(Self(value)) } else { None }
    }

    /// Its value.
    #[must_use]
    pub const fn get(self) -> u8 {
        self.0
    }

    /// Whether the client counts it a member: above Initiate (FACT `FUN_140590c70`).
    #[must_use]
    pub const fn is_member(self) -> bool {
        self.0 > Self::INITIATE.0
    }

    /// The install key of its name, `$ClubRank_<name>`, as a notice's argument (OBSERVED 6, ranks
    /// 3 to 8, `$ClubZone_ResetRank_Success`; the names `KClubRank`'s, FACT).
    #[must_use]
    pub fn key(self) -> String {
        const NAMES: [&str; 9] = [
            "Nonmember",
            "Invited",
            "Initiate",
            "Member",
            "Captain",
            "Manager",
            "Officer",
            "Leader",
            "Master",
        ];
        format!("$ClubRank_{}", NAMES[usize::from(self.0)])
    }
}

/// A club permission, `KClubRankPermissions` (FACT `0x141361E00`; the ids 1, 20, 22 and 24 are
/// deprecated and have no variant).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Permission {
    /// 0: build in the club world.
    Modify = 0,
    /// 2: speak in the club chat.
    ClubChatSpeak = 2,
    /// 3: bombs and other destructive tools.
    Bomb = 3,
    /// 4: terraform.
    Terraform = 4,
    /// 5: craft at a club workbench.
    Craft = 5,
    /// 6: invite.
    Invite = 6,
    /// 7: promote, never above the own rank.
    Promote = 7,
    /// 8: demote.
    Demote = 8,
    /// 9: kick.
    Kick = 9,
    /// 10: the club chest.
    ClubChest = 10,
    /// 11: the officer chest.
    OfficerChest = 11,
    /// 12: restrict zones (`/zonerestrict`).
    AccessControl = 12,
    /// 13: build in basic zones, shown "BasicModify".
    ZoneRestrictLow = 13,
    /// 14: build in expert zones, shown "ExpertModify".
    ZoneRestrictHigh = 14,
    /// 15: edit the message of the day.
    EditMotd = 15,
    /// 16: edit the ranks' permissions.
    EditPermissions = 16,
    /// 17: use fixtures.
    FixtureInteract = 17,
    /// 18: place and remove fixtures.
    FixtureAddRemove = 18,
    /// 19: buy and upgrade fixtures, pay their rent.
    FixturePurchaseUpgrade = 19,
    /// 21: the club's NPCs.
    ControlNpc = 21,
    /// 23: block and unblock players.
    Blocklist = 23,
    /// 25: hear the club chat.
    ClubChatListen = 25,
    /// 26: may become President.
    PresidentialCandidate = 26,
    /// 27: garden in the club world.
    Gardening = 27,
}

impl Permission {
    /// The 24 named permissions, by id.
    pub const ALL: [Self; 24] = [
        Self::Modify,
        Self::ClubChatSpeak,
        Self::Bomb,
        Self::Terraform,
        Self::Craft,
        Self::Invite,
        Self::Promote,
        Self::Demote,
        Self::Kick,
        Self::ClubChest,
        Self::OfficerChest,
        Self::AccessControl,
        Self::ZoneRestrictLow,
        Self::ZoneRestrictHigh,
        Self::EditMotd,
        Self::EditPermissions,
        Self::FixtureInteract,
        Self::FixtureAddRemove,
        Self::FixturePurchaseUpgrade,
        Self::ControlNpc,
        Self::Blocklist,
        Self::ClubChatListen,
        Self::PresidentialCandidate,
        Self::Gardening,
    ];

    /// Its id.
    #[must_use]
    pub const fn id(self) -> u8 {
        self as u8
    }

    /// The permission of id `id`; `None` for a deprecated or unknown one.
    #[must_use]
    pub(crate) fn from_id(id: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.id() == id)
    }

    /// Its enum name (FACT, the exe's table).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Modify => "Modify",
            Self::ClubChatSpeak => "ClubChatSpeak",
            Self::Bomb => "Bomb",
            Self::Terraform => "Terraform",
            Self::Craft => "Craft",
            Self::Invite => "Invite",
            Self::Promote => "Promote",
            Self::Demote => "Demote",
            Self::Kick => "Kick",
            Self::ClubChest => "ClubChest",
            Self::OfficerChest => "OfficerChest",
            Self::AccessControl => "AccessControl",
            Self::ZoneRestrictLow => "ZoneRestrictLow",
            Self::ZoneRestrictHigh => "ZoneRestrictHigh",
            Self::EditMotd => "EditMOTD",
            Self::EditPermissions => "EditPermissions",
            Self::FixtureInteract => "FixtureInteract",
            Self::FixtureAddRemove => "FixtureAddRemove",
            Self::FixturePurchaseUpgrade => "FixturePurchaseUpgrade",
            Self::ControlNpc => "ControlNPC",
            Self::Blocklist => "Blocklist",
            Self::ClubChatListen => "ClubChatListen",
            Self::PresidentialCandidate => "PresidentialCandidate",
            Self::Gardening => "Gardening",
        }
    }

    /// The name the install shows where it differs from the enum name (OBSERVED,
    /// `$ClubRankPermissions_*`).
    const fn shown(self) -> Option<&'static str> {
        match self {
            Self::ClubChatSpeak => Some("Speak"),
            Self::ClubChatListen => Some("Listen"),
            Self::ZoneRestrictLow => Some("BasicModify"),
            Self::ZoneRestrictHigh => Some("ExpertModify"),
            _ => None,
        }
    }

    /// The permission an enum name or a shown name names, in any case.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| {
            p.name().eq_ignore_ascii_case(name)
                || p.shown().is_some_and(|s| s.eq_ignore_ascii_case(name))
        })
    }

    /// The install key of its name, `$ClubRankPermissions_<name>`, as a notice's argument: the enum
    /// name, Speak and Listen for the chat's two (OBSERVED 13, Invite and FixtureInteract; the
    /// install holds a key for each of the 24).
    #[must_use]
    pub fn key(self) -> String {
        let name = match self {
            Self::ClubChatSpeak => "Speak",
            Self::ClubChatListen => "Listen",
            _ => self.name(),
        };
        format!("$ClubRankPermissions_{name}")
    }

    /// The permission a command names, by id or by name.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text.parse::<u8>() {
            Ok(id) => Self::from_id(id),
            Err(_) => Self::from_name(text),
        }
    }
}

/// The deprecated `KClubRankPermissions` ids and their enum names (FACT `0x141361E00`): no rule
/// reads them, but a rank's list may hold one (the official defaults hold 1, OBSERVED 4 clubs).
const DEPRECATED: [(u8, &str); 4] = [
    (1, "DEPRECATED_Interact"),
    (20, "DEPRECATED_SeniorModify"),
    (22, "DEPRECATED_ControlZone"),
    (24, "DEPRECATED_FixtureInventoryManagement"),
];

/// The id a data file's permission name names: a [`Permission`]'s, or a deprecated one's.
fn permission_id(name: &str) -> Option<u8> {
    Permission::from_name(name).map(Permission::id).or_else(|| {
        (DEPRECATED.iter())
            .find(|(_, deprecated)| deprecated.eq_ignore_ascii_case(name))
            .map(|&(id, _)| id)
    })
}

/// A set of permissions, bit n for id n.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Permissions(u32);

impl Permissions {
    /// None.
    pub const NONE: Self = Self(0);

    /// Every named permission (the deprecated ids never).
    pub const ALL: Self = {
        let mut bits = 0;
        let mut index = 0;
        while index < Permission::ALL.len() {
            bits |= 1 << Permission::ALL[index].id();
            index += 1;
        }
        Self(bits)
    };

    /// Every id `KClubRankPermissions` names, 0 to 27, the deprecated ones too.
    const KNOWN: u32 = (1 << 28) - 1;

    /// The permissions of `bits` (as stored), deprecated ids kept; a bit past 27 is dropped.
    #[must_use]
    pub const fn from_bits(bits: u32) -> Self {
        Self(bits & Self::KNOWN)
    }

    /// Whether it holds the id `id`, a deprecated one too.
    #[must_use]
    pub const fn has_id(self, id: u8) -> bool {
        id < 28 && self.0 & (1 << id) != 0
    }

    /// Its bits.
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Whether it holds `p`.
    #[must_use]
    pub const fn has(self, p: Permission) -> bool {
        self.0 & (1 << p.id()) != 0
    }

    /// It with `p` set or cleared.
    #[must_use]
    pub const fn with(self, p: Permission, on: bool) -> Self {
        if on {
            Self(self.0 | 1 << p.id())
        } else {
            Self(self.0 & !(1 << p.id()))
        }
    }

    /// Both together.
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Its permissions, by id.
    pub fn iter(self) -> impl Iterator<Item = Permission> {
        Permission::ALL.into_iter().filter(move |&p| self.has(p))
    }
}

/// A rank's build mask, which the client ANDs with a zone's required mask (FACT `FUN_14058f510`):
/// 0x40 with ZoneRestrictLow, 0x41 with Modify as well, 0xC1 with ZoneRestrictHigh too; 0 without
/// ZoneRestrictLow, so Modify alone builds nowhere.
#[must_use]
pub fn build_mask(permissions: Permissions) -> u32 {
    if !permissions.has(Permission::ZoneRestrictLow) {
        return 0;
    }
    if !permissions.has(Permission::Modify) {
        return 0x40;
    }
    if permissions.has(Permission::ZoneRestrictHigh) {
        0xC1
    } else {
        0x41
    }
}

/// The masks a zone may require, as the client's `/zonerestrict` sends them in `RestrictZone`
/// (FACT `FUN_14022d220`: `member`, `architect`, `officer` and `nobody`, the install's ModifyLow,
/// ModifyStandard, ModifyHigh and Unobtainable).
pub mod zone_masks {
    /// Ranks with ZoneRestrictLow.
    pub const BASIC: u32 = 0x40;
    /// Ranks with Modify as well: a zone's own mask until a club changes it (FACT `FUN_1407ce160`'s
    /// no-record default).
    pub const STANDARD: u32 = 0x01;
    /// Ranks with ZoneRestrictHigh as well.
    pub const EXPERT: u32 = 0x80;
    /// No rank: no build mask holds bit 31.
    pub const NOBODY: u32 = 0x8000_0000;
    /// Every mask the client sends.
    pub const ALL: [u32; 4] = [BASIC, STANDARD, EXPERT, NOBODY];
}

/// What a club's world requires of an edit in one zone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Zone {
    /// The build mask a rank's must meet ([`zone_masks`]), when it restricts by rank.
    pub mask: u32,
    /// Whether casual damage reaches it (`SetZoneDamageable`).
    pub damageable: bool,
    /// Whether it restricts by account (`SetZoneRestrictType` 0, the client's ByAccount): then
    /// only its builders may build there, whatever their rank (FACT `FUN_1407ce160`).
    pub by_account: bool,
    /// The accounts the club named its builders (`SetZoneRestrictPlayer` Modify).
    pub builders: BTreeSet<AccountId>,
}

impl Zone {
    /// A zone the club never changed (FACT, the client's policy without a record).
    pub const DEFAULT: Self = Self {
        mask: zone_masks::STANDARD,
        damageable: true,
        by_account: false,
        builders: BTreeSet::new(),
    };

    /// A vault club's zones (WIKI: a vault club's world is not modifiable).
    pub const VAULT: Self = Self {
        mask: zone_masks::NOBODY,
        damageable: false,
        by_account: false,
        builders: BTreeSet::new(),
    };
}

/// An object a vault club's world holds, around its spawn (data/clubs.yaml `vault_objects`).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VaultObject {
    /// Its prefab.
    pub prefab: String,
    /// Its offset in blocks from the spawn column.
    pub at: [i32; 3],
    /// Its quarter turns about the vertical axis.
    #[serde(default)]
    pub turns: u8,
}

/// What makes a club's world (data/clubs.yaml `world`; every value ours).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClubWorld {
    /// The look of every zone.
    pub biome: Biome,
    /// The hex rings of its grid.
    pub rings: u32,
    /// Seconds a world with no player stays loaded.
    pub linger_s: u32,
    /// The template version a new club world is made with.
    pub template: u32,
    /// The players it holds (WIKI 60; OBSERVED its `NM_WORLD_INFO` f7 60).
    pub capacity: u32,
    /// How many members may come in past [`ClubWorld::capacity`] (WIKI ten).
    pub members_over: u32,
    /// The most planted cells its garden holds (OBSERVED 500, the worlds' `gardeningservice`
    /// f2; crate::club_garden).
    pub garden_cap: usize,
}

/// data/clubs.yaml, read and checked ([`crate::data::Data::clubs`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClubData {
    /// The most clubs a player holds, invites counted (FACT five tiles).
    pub clubs_most: usize,
    /// The most members and invites a club holds (ours).
    pub members_most: usize,
    /// The longest club or rank name (FACT 30).
    pub name_most: usize,
    /// The longest MOTD (ours).
    pub motd_most: usize,
    /// Seconds between two invites of one player to one club (ours).
    pub invite_cooldown_s: i64,
    /// Seconds between two changes of the primary club (ours).
    pub primary_cooldown_s: i64,
    /// The rank an accepted invite gives (ours).
    pub joined_rank: Rank,
    /// The lowest rank a demotion reaches (ours).
    pub demote_floor: Rank,
    /// Seconds a Master may stay offline before a PresidentialCandidate takes the club over (WIKI
    /// 30 days).
    pub president_awol_s: i64,
    /// Each rank's default permission ids, ranks 0 to 8, in the official list order.
    defaults: [Vec<u8>; 9],
    /// How many members' power ranks a club's Club Power Rank (board 1100) sums, the best (WIKI
    /// 50).
    pub power_rank_members: usize,
    /// A club chest's slots (WIKI).
    pub chest_slots: u32,
    /// The slots a vault club's chests add (WIKI).
    pub vault_chest_bonus: u32,
    /// What makes a club's world.
    pub world: ClubWorld,
    /// What a vault club's world holds.
    pub vault_objects: Vec<VaultObject>,
    /// The club log's lengths (`log`).
    pub log: LogLengths,
    /// Club experience (`experience`).
    pub experience: ClubExperience,
    /// The Rally of Heroes' points and heroes (crate::club_heroes).
    pub heroes: crate::club_heroes::HeroData,
}

/// How long a club's log is (data/clubs.yaml `log`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogLengths {
    /// The entries the store keeps a club.
    pub kept: u32,
    /// The entries its record carries.
    pub shown: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClubsFile {
    clubs_most: usize,
    members_most: usize,
    name_most: usize,
    motd_most: usize,
    invite_cooldown_s: i64,
    primary_cooldown_s: i64,
    president_awol_s: i64,
    joined_rank: u8,
    demote_floor: u8,
    ranks: BTreeMap<u8, Vec<String>>,
    power_rank_members: usize,
    chest_slots: u32,
    vault_chest_bonus: u32,
    world: WorldFile,
    vault_objects: Vec<VaultObject>,
    log: LogLengths,
    experience: ClubExperience,
    heroes: crate::club_heroes::HeroData,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorldFile {
    biome: String,
    rings: u32,
    linger_s: u32,
    template: u32,
    capacity: u32,
    members_over: u32,
    garden_cap: usize,
}

impl ClubData {
    /// Reads and checks data/clubs.yaml's `text`.
    ///
    /// # Errors
    ///
    /// A [`DataError`] naming clubs.yaml: a text that does not parse, a rank missing or past 8, a
    /// permission name that names none or twice in a rank, a joined rank or a demotion floor that is
    /// not Initiate to Leader, a name length past 30, no clubs, a template version 0, a club world
    /// of no room or a biome that is none.
    pub(crate) fn parse(text: &str) -> Result<Self, DataError> {
        let fault = |what: String| DataError(format!("clubs.yaml: {what}"));
        let file: ClubsFile = serde_norway::from_str(text).map_err(|e| fault(e.to_string()))?;
        let mut defaults: [Vec<u8>; 9] = Default::default();
        for (&rank, names) in &file.ranks {
            let slot = defaults
                .get_mut(usize::from(rank))
                .ok_or_else(|| fault(format!("ranks.{rank} is no rank")))?;
            for name in names {
                let id = permission_id(name)
                    .ok_or_else(|| fault(format!("ranks.{rank}: {name} is no permission")))?;
                if slot.contains(&id) {
                    return Err(fault(format!("ranks.{rank}: {name} twice")));
                }
                slot.push(id);
            }
        }
        if file.ranks.len() != 9 {
            return Err(fault("ranks: every rank 0 to 8 needs a row".to_owned()));
        }
        let rank = |key: &str, value: u8| {
            Rank::new(value)
                .filter(|rank| (Rank::INITIATE..=Rank::LEADER).contains(rank))
                .ok_or_else(|| fault(format!("{key}: {value} is not a rank from 2 to 7")))
        };
        if !(1..=libretrv_store::CLUB_NAME_MAX).contains(&file.name_most) {
            return Err(fault(format!(
                "name_most: {} is not 1 to 30",
                file.name_most
            )));
        }
        if file.log.kept == 0 || file.experience.boost_base <= 0 {
            return Err(fault("log.kept or experience.boost_base is 0".to_owned()));
        }
        let world = &file.world;
        if file.clubs_most == 0
            || file.members_most < 2
            || world.template == 0
            || world.capacity == 0
        {
            return Err(fault(
                "clubs_most, members_most, world.template or world.capacity is too low".to_owned(),
            ));
        }
        let biome = Biome::ALL
            .into_iter()
            .find(|b| b.name() == file.world.biome);
        let biome =
            biome.ok_or_else(|| fault(format!("world.biome: {} is no biome", file.world.biome)))?;
        Ok(Self {
            clubs_most: file.clubs_most,
            members_most: file.members_most,
            name_most: file.name_most,
            motd_most: file.motd_most,
            invite_cooldown_s: file.invite_cooldown_s,
            primary_cooldown_s: file.primary_cooldown_s,
            president_awol_s: file.president_awol_s,
            joined_rank: rank("joined_rank", file.joined_rank)?,
            demote_floor: rank("demote_floor", file.demote_floor)?,
            defaults,
            power_rank_members: file.power_rank_members,
            chest_slots: file.chest_slots,
            vault_chest_bonus: file.vault_chest_bonus,
            world: ClubWorld {
                biome,
                rings: file.world.rings,
                linger_s: file.world.linger_s,
                template: file.world.template,
                capacity: file.world.capacity,
                members_over: file.world.members_over,
                garden_cap: file.world.garden_cap,
            },
            vault_objects: file.vault_objects,
            log: file.log,
            experience: file.experience,
            heroes: file.heroes.checked().map_err(fault)?,
        })
    }

    /// How many slots each chest of a club of `kind` holds, its club chest's and its officer
    /// chest's alike: `chest_slots`, and `vault_chest_bonus` more for a vault club (WIKI).
    #[must_use]
    pub fn chest_size(&self, kind: ClubType) -> usize {
        let bonus = if kind == ClubType::Storage {
            self.vault_chest_bonus
        } else {
            0
        };
        usize::try_from(self.chest_slots.saturating_add(bonus)).unwrap_or(0)
    }

    /// `rank`'s permissions until a club changes them: its list's.
    #[must_use]
    pub(crate) fn default_permissions(&self, rank: Rank) -> Permissions {
        let ids = self.defaults[usize::from(rank.get())].iter();
        Permissions::from_bits(ids.fold(0, |bits, &id| bits | 1 << id))
    }

    /// A club's Club Power Rank (board 1100) of its members' power ranks `ranks`: the sum of the
    /// best `power_rank_members` (WIKI).
    #[must_use]
    pub fn club_power_rank(&self, mut ranks: Vec<f64>) -> f64 {
        ranks.sort_by(|a, b| b.total_cmp(a));
        ranks.iter().take(self.power_rank_members).sum()
    }

    /// The ids of `held` as `rank`'s list shows them (CLUB_STATE f11): the ones its default
    /// holds in the default's order, then the others in the Master's default order, then by id.
    /// OBSERVED: an added permission goes on the end and a removed one closes the gap, and a reset
    /// gives the default order back; ours: a rank's later additions keep this order, not the
    /// order they were added in, which no store row keeps.
    #[must_use]
    pub fn permission_order(&self, rank: Rank, held: Permissions) -> Vec<u8> {
        let own = self.defaults[usize::from(rank.get())].iter().copied();
        let rest = (self.defaults[usize::from(Rank::MASTER.get())]
            .iter()
            .copied())
        .chain(0..28);
        let mut ids: Vec<u8> = own.filter(|&id| held.has_id(id)).collect();
        for id in rest {
            if held.has_id(id) && !ids.contains(&id) {
                ids.push(id);
            }
        }
        ids
    }
}

/// A member of a club, or an invite (rank 1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    /// The account's display name, `None` for one without (trvd shows `Player<id>`).
    pub name: Option<String>,
    /// Its rank, 1 to 8.
    pub rank: Rank,
    /// When it joined or was invited, in Unix seconds.
    pub joined_at: i64,
    /// Whether it joins the club chat.
    pub join_chat: bool,
    /// Its place in the member's own order of its clubs.
    pub position: i64,
    /// Whether this is the member's primary club.
    pub primary: bool,
    /// Its power rank when last seen (the roster's f12).
    pub power_rank: i64,
    /// When it was last online, Unix ms (the roster's f5); `None` before its first logout.
    pub last_online: Option<i64>,
}

/// What a club changed of a rank.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RankSetting {
    /// A custom name, `None` for the rank's own.
    pub name: Option<String>,
    /// Its permissions, `None` for data/clubs.yaml's default.
    pub permissions: Option<Permissions>,
}

/// A live club.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Club {
    /// Its id.
    pub id: ClubId,
    /// Its name.
    pub name: String,
    /// Its type.
    pub kind: ClubType,
    /// The message of the day, empty for none.
    pub motd: String,
    /// Its world.
    pub world: WorldId,
    /// Its members and invites, by local account id (module docs).
    pub members: BTreeMap<AccountId, Member>,
    /// What it changed of ranks 0 to 8.
    pub ranks: [RankSetting; 9],
    /// The accounts it blocked.
    pub blocked: BTreeSet<AccountId>,
    /// The zones of its world it changed, by key.
    pub zones: BTreeMap<u32, Zone>,
    /// Whether its fixtures' upkeep is paid by itself (`SetFixtureAutoPayEnabled`, the record's
    /// f27).
    pub fixture_auto_pay: bool,
    /// Its experience and level (the record's f15, f16 and f21).
    pub progress: Progress,
    /// Its log (the record's f7).
    pub log: ClubLog,
    /// The member and rank events of its last change (the record's f5 and f12), which only the
    /// states of that change show.
    pub recent: Recent,
    /// Its fixtures, Clubit vault and donations (part E, [`crate::club_fixtures`]).
    pub fixtures: crate::club_fixtures::Fixtures,
    /// The heroes at its Rally of Heroes, by point (f20, crate::club_heroes).
    pub heroes: crate::club_heroes::Heroes,
    /// Whether it opted out of the hub's Club HQ portals (`SetAllowInClubHQ`), which then pass
    /// over it (trvd's `club_hq`); shown by `RequestClubHQOptOutStatus`.
    pub hq_opt_out: bool,
    /// Its world's own name (`/renameworld`), `None` for the club's.
    pub world_name: Option<String>,
    /// Its world's text ID (`SetWorldTextId`, the record's f8), `None` for none.
    pub world_text_id: Option<String>,
}

impl Club {
    /// The club of a stored record. A member of a rank past 8 (no store holds one) is left out.
    #[must_use]
    pub(crate) fn from_record(record: ClubRecord) -> Self {
        let ClubRecord {
            club,
            members,
            ranks: rows,
            blocked,
            zones,
            builders,
            log,
            log_names,
            fixtures,
            heroes,
        } = record;
        let mut ranks: [RankSetting; 9] = Default::default();
        for row in rows {
            if let Some(slot) = ranks.get_mut(usize::from(row.rank)) {
                *slot = RankSetting {
                    name: row.name,
                    permissions: row.permissions.map(Permissions::from_bits),
                };
            }
        }
        let members = members
            .into_iter()
            .filter_map(|row| Some((row.account, member_of_row(&row)?)))
            .collect();
        let progress = Progress::of_row(&club);
        Self {
            id: club.id,
            name: club.name,
            kind: ClubType::from_value(club.kind.into()).unwrap_or(ClubType::World),
            motd: club.motd,
            world: club.world,
            members,
            ranks,
            blocked: blocked.into_iter().collect(),
            zones: zones_of(zones, builders),
            fixture_auto_pay: club.fixture_auto_pay,
            progress,
            log: ClubLog::of_rows(log, log_names),
            recent: Recent::default(),
            fixtures: crate::club_fixtures::Fixtures::from_rows(fixtures),
            heroes: crate::club_heroes::heroes_of(heroes),
            hq_opt_out: club.hq_opt_out,
            world_name: club.world_name,
            world_text_id: club.world_text_id,
        }
    }

    /// What its world requires in the zone `key` (module docs).
    #[must_use]
    pub fn zone(&self, key: u32) -> Zone {
        if self.kind == ClubType::Storage {
            return Zone::VAULT;
        }
        self.zones.get(&key).cloned().unwrap_or(Zone::DEFAULT)
    }

    /// `rank`'s permissions in this club: its own setting, else `data`'s default.
    #[must_use]
    pub fn permissions(&self, data: &ClubData, rank: Rank) -> Permissions {
        let setting = &self.ranks[usize::from(rank.get())];
        setting
            .permissions
            .unwrap_or_else(|| data.default_permissions(rank))
    }

    /// `rank`'s permission ids in this club, in its list's order ([`ClubData::permission_order`]).
    #[must_use]
    pub fn permission_ids(&self, data: &ClubData, rank: Rank) -> Vec<u8> {
        data.permission_order(rank, self.permissions(data, rank))
    }

    /// The name its world shows (WORLD_DATA f7): its own (`/renameworld`), else the club's
    /// (OBSERVED).
    #[must_use]
    pub fn world_name(&self) -> &str {
        self.world_name.as_deref().unwrap_or(&self.name)
    }

    /// How many members and invites it holds.
    fn count(&self) -> usize {
        self.members.len()
    }
}

/// The zones of stored `rows` and `builders`: a builder of a zone without a row joins that zone
/// as [`Zone::DEFAULT`] holds it.
fn zones_of(rows: Vec<ZoneRow>, builders: Vec<(u32, AccountId)>) -> BTreeMap<u32, Zone> {
    let mut zones: BTreeMap<u32, Zone> = (rows.into_iter())
        .map(|row| {
            let zone = Zone {
                mask: row.mask,
                damageable: row.damageable,
                by_account: row.by_account,
                builders: BTreeSet::new(),
            };
            (row.zone, zone)
        })
        .collect();
    for (key, account) in builders {
        let zone = zones.entry(key).or_insert(Zone::DEFAULT);
        zone.builders.insert(account);
    }
    zones
}

fn member_of_row(row: &MemberRow) -> Option<Member> {
    Some(Member {
        name: row.name.clone(),
        rank: Rank::new(row.rank).filter(|rank| *rank >= Rank::INVITED)?,
        joined_at: row.joined_at,
        join_chat: row.join_chat,
        position: row.position,
        primary: row.primary,
        power_rank: row.power_rank,
        last_online: row.last_online,
    })
}

/// An account's place in a club.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Standing {
    /// Its rank.
    pub rank: Rank,
    /// What its rank may do there.
    pub permissions: Permissions,
}

impl Standing {
    /// Whether it holds `p`.
    #[must_use]
    pub fn has(&self, p: Permission) -> bool {
        self.permissions.has(p)
    }
}

/// What an account's 0x188 shows of its clubs (FACT `FUN_1403976d0`, `FUN_140649bf0`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Badge {
    /// Its primary club and the club's name (f1, f0).
    pub primary: Option<(ClubId, String)>,
    /// When its primary club last changed, in Unix seconds (f2); `None` when not since trvd
    /// started.
    pub changed_at: Option<i64>,
    /// Its clubs in its own order (f3), invites left out.
    pub order: Vec<ClubId>,
}

/// A player an invite names, as trvd found it by name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Invitee {
    /// An online account, with its display name.
    Online {
        /// Its account.
        account: AccountId,
        /// Its display name.
        name: Option<String>,
    },
    /// An account that is not online.
    Offline,
    /// No account of that name.
    Unknown,
}

/// Which way a rank change goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RankWay {
    /// Up only (`PromoteMember`, `/club promote`).
    Promote,
    /// Down only (`DemoteMember`, `/club demote`).
    Demote,
    /// Either (`/club setrank`).
    Set,
}

/// What a rank permission list does (`/club add|remove|clearrankpermissions`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListWay {
    /// Grants the listed permissions.
    Add,
    /// Takes the listed permissions away.
    Remove,
    /// Leaves the rank none (ours: the list is not read).
    Clear,
}

/// A club request, its arguments already parsed by trvd.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Makes a club of the card's type: `card` the type of the card used or found, `None` for none;
    /// `by_card` for the card's own prompt, else `/club new`.
    Create {
        /// The name typed.
        name: String,
        /// The card's type.
        card: Option<ClubType>,
        /// Whether the card's prompt asked.
        by_card: bool,
    },
    /// Invites a player.
    Invite {
        /// The club.
        club: ClubId,
        /// The player.
        target: Invitee,
    },
    /// Accepts an invite.
    Accept {
        /// The club.
        club: ClubId,
    },
    /// Declines an invite.
    Decline {
        /// The club.
        club: ClubId,
    },
    /// Leaves a club.
    Leave {
        /// The club.
        club: ClubId,
    },
    /// Removes a member or takes an invite back.
    Kick {
        /// The club.
        club: ClubId,
        /// The member.
        target: AccountId,
    },
    /// Changes a member's rank: to `rank`, or one step `way` without one.
    SetRank {
        /// The club.
        club: ClubId,
        /// The member.
        target: AccountId,
        /// The new rank as asked.
        rank: Option<u8>,
        /// Which way it may go.
        way: RankWay,
    },
    /// Disbands a club.
    Disband {
        /// The club.
        club: ClubId,
    },
    /// Renames a club.
    Rename {
        /// The club.
        club: ClubId,
        /// The new name.
        name: String,
    },
    /// Makes a club the primary one, or none.
    MakePrimary {
        /// The club, `None` for none.
        club: Option<ClubId>,
    },
    /// Puts a club last in the player's order (`AddToDisplayPriorityList`).
    ShowLast {
        /// The club.
        club: ClubId,
    },
    /// Moves a club one place up in the player's order (`IncreaseClubDisplayPriority`).
    ShowEarlier {
        /// The club.
        club: ClubId,
    },
    /// Sets the message of the day.
    SetMotd {
        /// The club.
        club: ClubId,
        /// The message.
        text: String,
    },
    /// Sets whether the player joins the club chat.
    SetJoinChat {
        /// The club.
        club: ClubId,
        /// Joins.
        on: bool,
    },
    /// Grants or takes one permission of a rank (the window's grid).
    SetRankPermission {
        /// The club.
        club: ClubId,
        /// The rank as asked.
        rank: u8,
        /// The permission id as asked.
        permission: u8,
        /// Grants.
        on: bool,
    },
    /// Gives a rank its default permissions again.
    ResetRankPermissions {
        /// The club.
        club: ClubId,
        /// The rank as asked.
        rank: u8,
    },
    /// Changes a rank's permissions by a list (`/club add|remove|clearrankpermissions`).
    RankPermissions {
        /// The club.
        club: ClubId,
        /// The rank as asked.
        rank: u8,
        /// The permission ids as asked.
        permissions: Vec<u8>,
        /// What the list does.
        way: ListWay,
    },
    /// Names a rank, or gives it its own name again.
    SetRankName {
        /// The club.
        club: ClubId,
        /// The rank as asked.
        rank: u8,
        /// The name, `None` for the rank's own.
        name: Option<String>,
    },
    /// Blocks a player.
    Block {
        /// The club.
        club: ClubId,
        /// The player.
        target: AccountId,
    },
    /// Lifts a block.
    Unblock {
        /// The club.
        club: ClubId,
        /// The player.
        target: AccountId,
    },
    /// Opts the club out of the hub's Club HQ portals, or back in (`SetAllowInClubHQ`,
    /// `/club portalsoptout`, `/club portalsoptin`).
    SetHqAllowed {
        /// The club.
        club: ClubId,
        /// Allowed: opted in.
        allowed: bool,
    },
    /// Asks whether the club is in the Club HQ portals (`RequestClubHQOptOutStatus`).
    HqStatus {
        /// The club.
        club: ClubId,
    },
    /// Names the club's world (`/renameworld`, `WORLD_RENAME`), asked from within it.
    RenameWorld {
        /// The club whose world the asker stands in, `None` for a world of no club.
        club: Option<ClubId>,
        /// The name.
        name: String,
    },
    /// Gives the club's world a text ID, or takes it away with an empty one (`SetWorldTextId`,
    /// `/club setworldtextid`).
    SetWorldTextId {
        /// The club.
        club: ClubId,
        /// The text ID, as sent.
        text: String,
    },
    /// Sets the mask a zone of the club's world requires (`RestrictZone`, `/zonerestrict`).
    RestrictZone {
        /// The club.
        club: ClubId,
        /// The zone's key, as the client sent it.
        zone: u32,
        /// The mask, as the client sent it ([`zone_masks`]).
        mask: u32,
        /// The level's word, as the client sent it, which the answer repeats.
        level: String,
    },
    /// Sets whether casual damage reaches a zone (`SetZoneDamageable`, `/club setzonedamageable`).
    SetZoneDamageable {
        /// The club.
        club: ClubId,
        /// The zone's key, as the client sent it.
        zone: u32,
        /// Damageable.
        on: bool,
    },
    /// Sets whether a zone restricts by account or by rank (`SetZoneRestrictType`,
    /// `/club setzonerestricttype`).
    SetZoneRestrictType {
        /// The club.
        club: ClubId,
        /// The zone's key, as the client sent it.
        zone: u32,
        /// By account.
        by_account: bool,
    },
    /// Names a member a builder of a zone, or no longer (`SetZoneRestrictPlayer`,
    /// `/club setzonerestrictplayer`).
    SetZoneBuilder {
        /// The club.
        club: ClubId,
        /// The zone's key, as the client sent it.
        zone: u32,
        /// The member.
        target: AccountId,
        /// A builder (the client's Modify; None takes it away).
        on: bool,
    },
    /// Sets whether the club pays its fixtures' upkeep itself (`SetFixtureAutoPayEnabled`).
    SetFixtureAutoPay {
        /// The club.
        club: ClubId,
        /// Pays.
        on: bool,
    },
}

/// What a command asks, for its lines ([`ClubRefusal::key`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// A Club Card's prompt.
    CreateByCard,
    /// `/club new`.
    Create,
    /// An invite.
    Invite,
    /// An accept or a decline.
    Accept,
    /// A leave.
    Leave,
    /// A kick.
    Kick,
    /// A rank change.
    SetRank(RankWay),
    /// A disband.
    Disband,
    /// A rename.
    Rename,
    /// A primary club change; `true` for none.
    Primary(bool),
    /// A rank's permissions, by a `/club` list.
    RankPermissions,
    /// A rank's permissions, by the club window's grid (`SetRankPermission`,
    /// `ResetRankPermission`).
    RankGrid,
    /// A rank's name.
    RankName,
    /// A zone of the club's world.
    Zone,
    /// A block or an unblock.
    Block,
    /// The Club HQ opt-out or its status.
    Hq,
    /// Anything else.
    Other,
}

impl Ask {
    /// Every ask.
    pub const ALL: [Self; 20] = [
        Self::CreateByCard,
        Self::Create,
        Self::Invite,
        Self::Accept,
        Self::Leave,
        Self::Kick,
        Self::SetRank(RankWay::Promote),
        Self::SetRank(RankWay::Demote),
        Self::SetRank(RankWay::Set),
        Self::Disband,
        Self::Rename,
        Self::Primary(true),
        Self::Primary(false),
        Self::RankPermissions,
        Self::RankGrid,
        Self::RankName,
        Self::Zone,
        Self::Block,
        Self::Hq,
        Self::Other,
    ];

    /// Whether its answers are world notices on the world connection, `WORLD_LOC_NOTIFICATION`,
    /// rather than `#INFO` lines on the AS: a Club Card's (OBSERVED 3, success and name taken),
    /// the grid's (OBSERVED 19, its successes) and a zone's (OBSERVED 2, `RestrictZone`'s
    /// successes); their refusals and the other zone requests' answers INFERRED alike.
    #[must_use]
    pub const fn in_world(self) -> bool {
        matches!(self, Self::CreateByCard | Self::RankGrid | Self::Zone)
    }
}

impl Command {
    /// What it asks.
    #[must_use]
    pub fn ask(&self) -> Ask {
        match self {
            Self::Create { by_card: true, .. } => Ask::CreateByCard,
            Self::Create { .. } => Ask::Create,
            Self::Invite { .. } => Ask::Invite,
            Self::Accept { .. } | Self::Decline { .. } => Ask::Accept,
            Self::Leave { .. } => Ask::Leave,
            Self::Kick { .. } => Ask::Kick,
            Self::SetRank { way, .. } => Ask::SetRank(*way),
            Self::Disband { .. } => Ask::Disband,
            Self::Rename { .. } => Ask::Rename,
            Self::MakePrimary { club } => Ask::Primary(club.is_none()),
            Self::SetRankPermission { .. } | Self::ResetRankPermissions { .. } => Ask::RankGrid,
            Self::RankPermissions { .. } => Ask::RankPermissions,
            Self::SetRankName { .. } => Ask::RankName,
            Self::RestrictZone { .. }
            | Self::SetZoneDamageable { .. }
            | Self::SetZoneRestrictType { .. }
            | Self::SetZoneBuilder { .. } => Ask::Zone,
            Self::Block { .. } | Self::Unblock { .. } => Ask::Block,
            Self::SetHqAllowed { .. } | Self::HqStatus { .. } => Ask::Hq,
            _ => Ask::Other,
        }
    }
}

/// Why a club request was refused. Each answers with an install key ([`ClubRefusal::key`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ClubRefusal {
    /// No live club of that id or name.
    #[error("no such club")]
    NoSuchClub,
    /// The asker holds no place in the club.
    #[error("not a member")]
    NotMember,
    /// The asker's rank lacks the permission.
    #[error("no permission")]
    NoPermission,
    /// The target's rank, or the rank asked, is not below the asker's.
    #[error("rank too low")]
    RankTooLow,
    /// No account of the name.
    #[error("no such player")]
    TargetNotFound,
    /// The player is not online.
    #[error("player offline")]
    TargetOffline,
    /// The target holds no place in the club.
    #[error("target not in the club")]
    TargetNotMember,
    /// The target is in the club already.
    #[error("already a member")]
    AlreadyMember,
    /// The target is invited already.
    #[error("already invited")]
    AlreadyInvited,
    /// The asker has no invite to the club.
    #[error("not invited")]
    NotInvited,
    /// The asker holds `clubs_most` clubs.
    #[error("too many clubs")]
    TooManyClubs,
    /// The target holds `clubs_most` clubs.
    #[error("target in too many clubs")]
    TargetTooManyClubs,
    /// The asker's last club needs a primary club first.
    #[error("needs a primary club")]
    NeedPrimary,
    /// The target's last club needs a primary club first.
    #[error("target needs a primary club")]
    TargetNeedsPrimary,
    /// The club holds `members_most`.
    #[error("club full")]
    ClubFull,
    /// The target was invited within `invite_cooldown_s`.
    #[error("invite cooldown")]
    Cooldown,
    /// A live club holds the name.
    #[error("name taken")]
    NameTaken,
    /// The name breaks the rule.
    #[error("name not allowed")]
    BadName,
    /// The rank asked is none, or out of the move's range.
    #[error("bad rank")]
    BadRank,
    /// The member is at that rank already.
    #[error("already at that rank")]
    AlreadyRank,
    /// The permission id names none.
    #[error("bad permission")]
    BadPermission,
    /// The primary club changed within `primary_cooldown_s`.
    #[error("primary cooldown")]
    PrimaryCooldown,
    /// That club is primary already, or none is.
    #[error("already primary")]
    AlreadyPrimary,
    /// The asker's account is blocked by the club.
    #[error("blocked")]
    Blocked,
    /// No Club Card to make the club with.
    #[error("no club card")]
    NoCard,
    /// A request trvd does not serve.
    #[error("not served")]
    Unsupported,
    /// A zone request from outside the club's world (the client refuses those itself, FACT
    /// `FUN_14022d220`).
    #[error("not in the club's world")]
    NotClubWorld,
    /// A block of a member or an invite (FACT the install's text).
    #[error("a member is not blocked")]
    CantBlockMember,
    /// A block of a blocked player.
    #[error("already blocked")]
    AlreadyBlocked,
    /// An unblock of a player not blocked.
    #[error("not blocked")]
    NotBlocked,
    /// The club's world holds its `world.capacity` players, `members_over` more for a member.
    #[error("club world full")]
    WorldFull,
}

/// The install keys of the success lines (FACT the install's text; OBSERVED that the server sends
/// the card's, the grid's and `RestrictZone`'s, the 2026-12-05 capture; INFERRED the rest).
pub mod lines {
    /// A Club Card's club made: "Successfully created club: {0}".
    pub const CREATED_BY_CARD: &str = "$Club_Create_Response_Success";
    /// `/club new`'s club made.
    pub const CREATED: &str = "$ClubCommand_CreatedClub";
    /// An invite sent.
    pub const INVITE_SENT: &str = "$ClubCommand_InviteSent";
    /// An invite accepted.
    pub const ACCEPTED: &str = "$ClubCommand_AcceptInvite_Success";
    /// A member kicked.
    pub const KICKED: &str = "$ClubCommand_MemberKicked";
    /// A member promoted.
    pub const PROMOTED: &str = "$ClubCommand_PromoteSuccess";
    /// A member demoted.
    pub const DEMOTED: &str = "$ClubCommand_DemoteSuccess";
    /// A club renamed.
    pub const RENAMED: &str = "$ClubCommand_ClubRenameSuccess";
    /// A rank's permissions changed.
    pub const RANK_PERMISSIONS: &str = "$ClubCommand_RankPermissionsSuccess";
    /// A rank named.
    pub const RANK_NAME: &str = "$ClubCommand_SetRankSuccess";
    /// A zone restricted by account or by rank.
    pub const RESTRICT_TYPE: &str = "$ClubZone_RestrictType_Success";
    /// A zone's builder named or taken away.
    pub const BUILDER: &str = "$ClubZone_RestrictPlayer_SetPlayerPermissions_Success";
    /// The grid granted a rank a permission: "Club rank now has access to {0}.", the permission's
    /// key ([`super::Permission::key`]).
    pub const GRANTED: &str = "$ClubZone_AddRankPermissions_Success";
    /// The grid took a permission from a rank: "Club rank no longer has access to {0}.".
    pub const TAKEN: &str = "$ClubZone_RemoveRankPermissions_Success";
    /// A rank's permissions reset: "Permissions for club rank {0} have been reset", the rank's key
    /// ([`super::Rank::key`]).
    pub const RESET: &str = "$ClubZone_ResetRank_Success";
    /// A zone's level set: its text is "{0}" alone, the level's word as sent (OBSERVED 2).
    pub const LEVEL_SET: &str = "$SlashCommand_ZoneRestrict_PrivilegeLevelSet";
    /// A zone made damageable.
    pub const DAMAGEABLE: &str = "$ClubZone_SetDamageable_SuccessDamageable";
    /// A zone made impervious to casual damage.
    pub const IMPERVIOUS: &str = "$ClubZone_SetDamageable_SuccessImpervious";
    /// A player blocked: "Player blocked from entering club world.".
    pub const BLOCKED: &str = "$PlayerCommand_Club_AddToBlocklist_AddSuccess";
    /// A block lifted: "Player is now allowed to enter club world again.".
    pub const UNBLOCKED: &str = "$PlayerCommand_Club_AddToBlocklist_RemoveSuccess";
    /// A blocked player standing in the club's world, sent to the hub: "You are now blocked from
    /// that Club World and have been moved back to the Hub." (to that player).
    pub const BLOCKED_OUT: &str = "$PlayerCommand_Club_Blocklist_KickedFromClubworld";
    /// The club is in the Club HQ portals: "This club is allowed for portals in Club HQ. ...".
    pub const HQ_ALLOWED: &str = "$CmdClub_GetPortalOptOut_Allow";
    /// The club opted out: "This club is not allowed for portals in Club HQ. ...".
    pub const HQ_NOT_ALLOWED: &str = "$CmdClub_GetPortalOptOut_NotAllow";

    /// What a zone's new mask asks of a rank, after [`LEVEL_SET`], with no argument (OBSERVED
    /// ModifyHigh for 0x80 and ModifyLow for 0x40; the install's other two by their texts).
    #[must_use]
    pub fn level_needs(mask: u32) -> &'static str {
        use super::zone_masks;
        match mask {
            zone_masks::BASIC => "$SlashCommand_ZoneRestrict_RankPermissionsNeeded_ModifyLow",
            zone_masks::EXPERT => "$SlashCommand_ZoneRestrict_RankPermissionsNeeded_ModifyHigh",
            zone_masks::NOBODY => "$SlashCommand_ZoneRestrict_RankPermissionsNeeded_Unobtainable",
            _ => "$SlashCommand_ZoneRestrict_RankPermissionsNeeded_ModifyStandard",
        }
    }

    /// One answer of a request: an install key and its arguments, `{0}` first.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Line {
        /// The install key.
        pub key: &'static str,
        /// Its arguments, as the client fills them in: a club's name, or another install key.
        pub args: Vec<String>,
    }

    impl Line {
        /// `key` with no argument.
        #[must_use]
        pub const fn bare(key: &'static str) -> Self {
            Self {
                key,
                args: Vec::new(),
            }
        }

        /// `key` with the one argument `arg`.
        #[must_use]
        pub fn with(key: &'static str, arg: String) -> Self {
            Self {
                key,
                args: vec![arg],
            }
        }
    }

    /// The line of a request the book allowed but the store could not write (ours: the install's
    /// failure line of the request, `$ClubCommand_InsufficientPrivileges` where it has none).
    #[must_use]
    pub fn failed(ask: super::Ask) -> &'static str {
        use super::{Ask, RankWay};
        match ask {
            Ask::Invite | Ask::Accept => "$ClubCommand_AcceptInvite_Failed",
            Ask::Kick => "$ClubCommand_KickFailed",
            Ask::SetRank(RankWay::Promote) => "$ClubCommand_PromoteFail",
            Ask::SetRank(_) => "$ClubCommand_DemoteFail",
            Ask::Rename => "$ClubCommand_ClubRenameFail",
            Ask::RankPermissions | Ask::RankGrid => "$ClubCommand_RankPermissionsFail",
            Ask::RankName => "$ClubCommand_SetRankFail",
            Ask::Block => "$PlayerCommand_Club_AddToBlocklist_Failure",
            _ => "$ClubCommand_InsufficientPrivileges",
        }
    }
}

impl ClubRefusal {
    /// Every refusal.
    pub const ALL: [Self; 31] = [
        Self::NoSuchClub,
        Self::NotMember,
        Self::NoPermission,
        Self::RankTooLow,
        Self::TargetNotFound,
        Self::TargetOffline,
        Self::TargetNotMember,
        Self::AlreadyMember,
        Self::AlreadyInvited,
        Self::NotInvited,
        Self::TooManyClubs,
        Self::TargetTooManyClubs,
        Self::NeedPrimary,
        Self::TargetNeedsPrimary,
        Self::ClubFull,
        Self::Cooldown,
        Self::NameTaken,
        Self::BadName,
        Self::BadRank,
        Self::AlreadyRank,
        Self::BadPermission,
        Self::PrimaryCooldown,
        Self::AlreadyPrimary,
        Self::Blocked,
        Self::NoCard,
        Self::Unsupported,
        Self::NotClubWorld,
        Self::CantBlockMember,
        Self::AlreadyBlocked,
        Self::NotBlocked,
        Self::WorldFull,
    ];

    /// The install key it answers `ask` with (FACT the keys, ours the pairing).
    #[must_use]
    pub fn key(self, ask: Ask) -> &'static str {
        use Ask as A;
        match (self, ask) {
            (Self::NoSuchClub, A::Accept) => "$ClubCommand_ClubIDDoesNotExist",
            (Self::NoSuchClub, _) => "$ClubCommand_ClubDoesNotExist",
            (Self::NotMember, A::Primary(_)) => "$ClubCommand_MakePrimary_NotAMember",
            (Self::NotMember, _) => "$ClubCommand_YouNotMember",
            (Self::NoPermission | Self::RankTooLow, A::Invite) => "$ClubCommand_NoInvitePermission",
            (Self::NoPermission | Self::RankTooLow, A::SetRank(RankWay::Promote)) => {
                "$ClubCommand_YouCantPromote"
            }
            (Self::NoPermission | Self::RankTooLow, A::SetRank(RankWay::Demote)) => {
                "$ClubCommand_YouCantDemote"
            }
            (Self::NoPermission | Self::RankTooLow, A::Kick) => "$ClubCommand_CantKickThatMember",
            (Self::NoPermission | Self::RankTooLow, A::Disband) => "$Club_DisbandRankLow",
            (Self::NoPermission | Self::RankTooLow, A::Hq) => {
                "$CmdClub_PortalsOptOut_InsufficientPermissions"
            }
            (Self::NoPermission | Self::RankTooLow, A::Block) => {
                "$PlayerCommand_Club_AddToBlocklist_Failure"
            }
            (Self::NoPermission | Self::RankTooLow, A::Rename) => "$ClubCommand_ClubRenameFail",
            (
                Self::NoPermission | Self::RankTooLow,
                A::RankPermissions | A::RankGrid | A::RankName,
            ) => "$ClubCommand_InsufficientPrivilegesRankChange",
            (Self::NoPermission | Self::RankTooLow | Self::NoCard, _) => {
                "$ClubCommand_InsufficientPrivileges"
            }
            (Self::TargetNotFound | Self::TargetOffline, _) => "$ClubCommand_NotOnline",
            (Self::TargetNotMember, A::Zone) => {
                "$ClubZone_AccountPermissions_FailedToFindClubMember"
            }
            (Self::TargetNotMember, _) => "$ClubCommand_TargetNotInClub",
            (Self::AlreadyMember | Self::Blocked, _) => "$ClubCommand_MayNotInvite",
            (Self::AlreadyInvited, _) => "$ClubCommand_Invite_AlreadyInvited",
            (Self::NotInvited, _) => "$ClubCommand_YouWerentInvited",
            (Self::TooManyClubs, A::CreateByCard) => "$Club_Create_Response_TooManyClubs",
            (Self::TooManyClubs, _) => "$ClubCommand_YouInTooManyClubs",
            (Self::TargetTooManyClubs, _) => "$ClubCommand_Invite_AlreadyInMaxClubs",
            (Self::NeedPrimary, A::CreateByCard) => {
                "$Club_Create_Response_MustPickPrimaryClubFirst"
            }
            (Self::NeedPrimary, A::Create) => "$ClubCommand_New_MustPickPrimaryClubFirst",
            (Self::NeedPrimary, A::Primary(_)) => {
                "$ClubCommand_MakePrimary_FiveClubMembersMustHavePrimaryClub"
            }
            (Self::NeedPrimary, _) => "$ClubCommand_AcceptInvite_Failed",
            (Self::TargetNeedsPrimary, _) => "$ClubCommand_Invite_MustPickPrimaryClubFirst",
            (Self::ClubFull, _) => "$ClubCommand_ClubFull",
            (Self::Cooldown, _) => "$ClubCommand_Invite_Cooldown",
            (Self::NameTaken, A::CreateByCard) => "$Club_Create_Response_NameTaken",
            (Self::NameTaken, A::Rename) => "$ClubCommand_RenameNameTaken",
            (Self::NameTaken, _) => "$ClubCommand_NameTakenFailure",
            (Self::BadName, A::CreateByCard) => "$Club_Create_Response_BadName",
            (Self::BadName, A::Rename) => "$ClubCommand_RenameNotAllowed",
            (Self::BadName, A::RankName) => "$ClubCommand_RankNameNotAllowed",
            (Self::BadName, _) => "$ClubCommand_NameNotAllowed",
            (Self::BadRank, A::SetRank(RankWay::Promote)) => "$ClubCommand_MaxPromoteRank",
            (Self::BadRank, A::SetRank(RankWay::Demote)) => "$ClubCommand_MinDemoteRank",
            (Self::BadRank, _) => "$ClubCommand_InvalidRankID",
            (Self::AlreadyRank, _) => "$ClubCommand_SetRank_TargetAlreadyRank",
            (Self::BadPermission, A::Zone) => "$ClubCommand_InsufficientPrivileges",
            (Self::BadPermission, _) => "$ClubCommand_RankPermissionsFail",
            (Self::PrimaryCooldown, _) => "$ClubCommand_MakePrimary_StillUnderCooldown",
            (Self::AlreadyPrimary, A::Primary(true)) => "$ClubCommand_MakePrimary_AlreadyNoPrimary",
            (Self::AlreadyPrimary, _) => "$ClubCommand_MakePrimary_AlreadyPrimaringThatClub",
            (Self::Unsupported, _) => "$ClubCommand_PlatformNotSupported",
            (Self::NotClubWorld, _) => "$Club_NotAClubWorld",
            (Self::CantBlockMember, _) => {
                "$PlayerCommand_Club_AddToBlocklist_CantBlocklistClubMembers"
            }
            (Self::AlreadyBlocked, _) => "$PlayerCommand_Club_AddToBlocklist_AlreadyBlocked",
            (Self::NotBlocked, _) => "$PlayerCommand_Club_AddToBlocklist_PlayerNotBlocked",
            (Self::WorldFull, _) => "$WorldFullError",
        }
    }
}

/// What a request changes ([`Book::plan`]): the store writes in order, and what to tell.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// Who asked.
    pub by: Option<AccountId>,
    /// When, in Unix seconds.
    pub at: i64,
    /// The writes, in order ([`libretrv_store::Clubs::write`]).
    pub changes: Vec<ClubChange>,
    /// A club to make: the store makes it with its world ([`libretrv_store::Clubs::create`]), then
    /// [`Book::insert`] takes the record in.
    pub create: Option<NewClub>,
    /// The clubs whose state changed (every online member and invite is sent it).
    pub touched: BTreeSet<ClubId>,
    /// The places that went: each account told its club is gone for it.
    pub removed: Vec<(ClubId, AccountId)>,
    /// The accounts whose 0x188 changed.
    pub badges: BTreeSet<AccountId>,
    /// The zones that changed, by club and key (its world's players are sent each record).
    pub zoned: BTreeSet<(ClubId, u32)>,
    /// The asker's answers when it is done, in order; none for a silent request.
    pub lines: Vec<lines::Line>,
    /// The member and rank events each club's state shows with this change ([`Recent`]).
    pub events: BTreeMap<ClubId, (Vec<MemberEvent>, Vec<RankEvent>)>,
}

impl Plan {
    /// Answers the asker with `key`, no argument.
    fn say(&mut self, key: &'static str) {
        self.lines.push(lines::Line::bare(key));
    }
}

/// The clubs and their rules (module docs).
#[derive(Clone, Debug)]
pub struct Book {
    clubs: BTreeMap<ClubId, Club>,
    data: ClubData,
    /// The last invite of each player to each club, for the cooldown (in memory: a restart ends it).
    invited_at: BTreeMap<(ClubId, AccountId), i64>,
    /// The last primary change of each account (0x188 f2; the store keeps it, migration 0031).
    primary_at: BTreeMap<AccountId, i64>,
    /// The club levels ([`Book::set_levels`]).
    levels: libretrv_content::tables::ClubLevels,
}

type Ruled<T> = Result<T, ClubRefusal>;

impl Book {
    /// A book with no clubs.
    #[must_use]
    pub fn new(data: ClubData) -> Self {
        Self {
            clubs: BTreeMap::new(),
            data,
            invited_at: BTreeMap::new(),
            primary_at: BTreeMap::new(),
            levels: libretrv_content::tables::ClubLevels::default(),
        }
    }

    /// The book of `store`'s live clubs.
    ///
    /// # Errors
    ///
    /// The store's.
    pub fn load(store: &mut Store, data: ClubData) -> Result<Self, StoreError> {
        let mut book = Self::new(data);
        for record in store.clubs().live()? {
            book.insert(record);
        }
        for kept in store.clubs().accounts()? {
            if let Some(at) = kept.primary_at {
                book.primary_at.insert(kept.account, at);
            }
        }
        Ok(book)
    }

    /// Takes in a club the store made or holds.
    pub fn insert(&mut self, record: ClubRecord) {
        let club = Club::from_record(record);
        self.clubs.insert(club.id, club);
    }

    /// data/clubs.yaml.
    #[must_use]
    pub fn data(&self) -> &ClubData {
        &self.data
    }

    /// A live club.
    #[must_use]
    pub fn club(&self, club: ClubId) -> Option<&Club> {
        self.clubs.get(&club)
    }

    /// The heroes of the live club `club`, to change (crate::club_heroes).
    pub fn heroes_mut(&mut self, club: ClubId) -> Option<&mut crate::club_heroes::Heroes> {
        self.clubs.get_mut(&club).map(|club| &mut club.heroes)
    }

    /// Every live club, by id.
    pub fn clubs(&self) -> impl Iterator<Item = &Club> {
        self.clubs.values()
    }

    /// The live club whose world is `world`.
    #[must_use]
    pub fn club_of_world(&self, world: WorldId) -> Option<ClubId> {
        self.clubs()
            .find(|club| club.world == world)
            .map(|club| club.id)
    }

    /// Whether `account` may enter `club`'s world while `present` players are in it or on their
    /// way (module docs): the rank it enters under, its own, or [`Rank::NONMEMBER`] for a visitor,
    /// who holds no permission there (FACT `FUN_140590540`, `FUN_140590ac0`). An admin's visit is
    /// trvd's to allow.
    ///
    /// # Errors
    ///
    /// [`ClubRefusal::NoSuchClub`] for no live club, [`ClubRefusal::Blocked`] for a blocked
    /// account, [`ClubRefusal::NotMember`] for one below Member in a vault club's world,
    /// [`ClubRefusal::WorldFull`] for no room.
    pub fn admits(
        &self,
        club: ClubId,
        account: AccountId,
        present: usize,
    ) -> Result<Rank, ClubRefusal> {
        let found = self.club(club).ok_or(ClubRefusal::NoSuchClub)?;
        if found.blocked.contains(&account) {
            return Err(ClubRefusal::Blocked);
        }
        let rank = (found.members.get(&account)).map_or(Rank::NONMEMBER, |member| member.rank);
        if found.kind == ClubType::Storage && !rank.is_member() {
            return Err(ClubRefusal::NotMember);
        }
        let world = &self.data.world;
        let over = if rank.is_member() {
            world.members_over
        } else {
            0
        };
        let room = usize::try_from(world.capacity.saturating_add(over)).unwrap_or(usize::MAX);
        if present >= room {
            return Err(ClubRefusal::WorldFull);
        }
        Ok(rank)
    }

    /// `rank`'s permissions in `club` (none for no live club).
    #[must_use]
    pub fn permissions(&self, club: ClubId, rank: Rank) -> Permissions {
        self.club(club)
            .map_or(Permissions::NONE, |club| club.permissions(&self.data, rank))
    }

    /// Whether `account` holds a place in `club` whose rank has `p`.
    #[must_use]
    pub fn has(&self, club: ClubId, account: AccountId, p: Permission) -> bool {
        self.standing(club, account)
            .is_some_and(|standing| standing.has(p))
    }

    /// `account`'s place in `club`, invites included.
    #[must_use]
    pub fn standing(&self, club: ClubId, account: AccountId) -> Option<Standing> {
        let club = self.club(club)?;
        let rank = club.members.get(&account)?.rank;
        Some(Standing {
            rank,
            permissions: club.permissions(&self.data, rank),
        })
    }

    /// Whether `account` may make a change of `damage_type` (31 a placement, 3 mining) in the zone
    /// `zone` of `club`'s world: the client's policy (module docs). Refused for no live club, and,
    /// in a zone restricted by rank, for a visitor, which holds no place in the club, whatever its
    /// rank 0 holds (FACT `FUN_1407ce160`: the client holds no record of a club it is not in,
    /// `FUN_1402357c0`); in one restricted by account, for an account the club did not name its
    /// builder.
    #[must_use]
    pub fn builds(&self, club: ClubId, account: AccountId, zone: u32, damage_type: i64) -> bool {
        let Some(found) = self.club(club) else {
            return false;
        };
        let standing = self.standing(club, account);
        let required = found.zone(zone);
        let allowed = if required.by_account {
            required.builders.contains(&account)
        } else {
            standing.is_some_and(|standing| build_mask(standing.permissions) & required.mask != 0)
        };
        let bombs = standing.is_some_and(|standing| standing.has(Permission::Bomb));
        allowed
            && (matches!(damage_type, PLACE_DAMAGE | MINING_DAMAGE)
                || (bombs && required.damageable))
    }

    /// Whether `account` takes part in `club`'s chat with `p` (`ClubChatSpeak` to be heard,
    /// `ClubChatListen` to hear): above an invite, its rank holding `p`, and its own join chat on.
    #[must_use]
    pub fn chats(&self, club: ClubId, account: AccountId, p: Permission) -> bool {
        let Some(found) = self.club(club) else {
            return false;
        };
        found.members.get(&account).is_some_and(|member| {
            member.rank > Rank::INVITED
                && member.join_chat
                && found.permissions(&self.data, member.rank).has(p)
        })
    }

    /// The clubs whose chat `account` hears ([`Book::chats`] with `ClubChatListen`), each with
    /// its name: the chat channels its client is joined to.
    #[must_use]
    pub fn heard_channels(&self, account: AccountId) -> BTreeMap<ClubId, String> {
        (self.clubs_of(account).into_iter())
            .filter(|&club| self.chats(club, account, Permission::ClubChatListen))
            .filter_map(|club| Some((club, self.club(club)?.name.clone())))
            .collect()
    }

    /// `account`'s clubs and invites, in its order.
    #[must_use]
    pub fn clubs_of(&self, account: AccountId) -> Vec<ClubId> {
        let mut held: Vec<(i64, ClubId)> = (self.clubs.values())
            .filter_map(|club| Some((club.members.get(&account)?.position, club.id)))
            .collect();
        held.sort_unstable();
        held.into_iter().map(|(_, club)| club).collect()
    }

    /// `account`'s name is now `name` (`None` while it has none) in each club it holds a place
    /// in, as the store's join reads it (a rename); the clubs it changed.
    pub fn renamed(&mut self, account: AccountId, name: Option<&str>) -> Vec<ClubId> {
        let mut changed = Vec::new();
        for club in self.clubs.values_mut() {
            if let Some(member) = club.members.get_mut(&account)
                && member.name.as_deref() != name
            {
                member.name = name.map(str::to_owned);
                changed.push(club.id);
            }
        }
        changed
    }

    /// Notes what was seen of `account` in each club it holds a place in: its power rank at a
    /// world entry, when it was last online at a logout (Unix ms); each left as it is when
    /// `None`. Whether a club's record changed.
    pub fn seen(
        &mut self,
        account: AccountId,
        power_rank: Option<i64>,
        last_online: Option<i64>,
    ) -> bool {
        let mut changed = false;
        for club in self.clubs.values_mut() {
            let Some(member) = club.members.get_mut(&account) else {
                continue;
            };
            let before = (member.power_rank, member.last_online);
            member.power_rank = power_rank.unwrap_or(member.power_rank);
            member.last_online = last_online.or(member.last_online);
            changed |= before != (member.power_rank, member.last_online);
        }
        changed
    }

    /// What `account`'s 0x188 shows.
    #[must_use]
    pub fn badge(&self, account: AccountId) -> Badge {
        let order: Vec<ClubId> = (self.clubs_of(account).into_iter())
            .filter(|&club| self.rank_in(club, account) > Rank::INVITED)
            .collect();
        Badge {
            primary: self
                .primary_of(account)
                .and_then(|club| Some((club, self.club(club)?.name.clone()))),
            changed_at: self.primary_at.get(&account).copied(),
            order,
        }
    }

    /// The club `name` names for `account`: one of its own first, then any, without case.
    #[must_use]
    pub fn find(&self, account: AccountId, name: &str) -> Option<ClubId> {
        let name = name.trim();
        let named = |club: &&Club| club.name.eq_ignore_ascii_case(name);
        let own = self.clubs_of(account).into_iter();
        (own.filter_map(|id| self.club(id)).find(named))
            .or_else(|| self.clubs.values().find(named))
            .map(|club| club.id)
    }

    fn rank_in(&self, club: ClubId, account: AccountId) -> Rank {
        self.club(club)
            .and_then(|club| club.members.get(&account))
            .map_or(Rank::NONMEMBER, |member| member.rank)
    }

    fn primary_of(&self, account: AccountId) -> Option<ClubId> {
        (self.clubs.values())
            .find(|club| club.members.get(&account).is_some_and(|m| m.primary))
            .map(|club| club.id)
    }

    fn count_of(&self, account: AccountId) -> usize {
        (self.clubs.values())
            .filter(|club| club.members.contains_key(&account))
            .count()
    }

    fn next_position(&self, account: AccountId, besides: Option<ClubId>) -> i64 {
        (self.clubs.values())
            .filter(|club| Some(club.id) != besides)
            .filter_map(|club| club.members.get(&account))
            .map(|member| member.position + 1)
            .max()
            .unwrap_or(0)
    }

    fn live(&self, club: ClubId) -> Ruled<&Club> {
        self.club(club).ok_or(ClubRefusal::NoSuchClub)
    }

    /// The asker's place: in the club and past an invite.
    fn place(&self, club: ClubId, account: AccountId) -> Ruled<(&Club, Standing)> {
        let found = self.live(club)?;
        let standing = self.standing(club, account);
        match standing {
            Some(standing) if standing.rank > Rank::INVITED => Ok((found, standing)),
            _ => Err(ClubRefusal::NotMember),
        }
    }

    /// The asker's place, with `p`.
    fn holding(&self, club: ClubId, account: AccountId, p: Permission) -> Ruled<(&Club, Standing)> {
        let (found, standing) = self.place(club, account)?;
        if standing.has(p) {
            Ok((found, standing))
        } else {
            Err(ClubRefusal::NoPermission)
        }
    }

    /// A rank a rank-permission command may change: a rank, below the asker's.
    fn editable_rank(standing: Standing, rank: u8) -> Ruled<Rank> {
        let rank = Rank::new(rank).ok_or(ClubRefusal::BadRank)?;
        if rank >= standing.rank || rank == Rank::MASTER {
            return Err(ClubRefusal::RankTooLow);
        }
        Ok(rank)
    }

    fn row(club: &Club, account: AccountId, member: &Member) -> MemberRow {
        MemberRow {
            club: club.id,
            account,
            name: member.name.clone(),
            rank: member.rank.get(),
            joined_at: member.joined_at,
            join_chat: member.join_chat,
            position: member.position,
            primary: member.primary,
            power_rank: member.power_rank,
            last_online: member.last_online,
        }
    }

    /// A member's row changed by `change`.
    fn changed(club: &Club, account: AccountId, change: impl FnOnce(&mut Member)) -> ClubChange {
        let mut member = club.members[&account].clone();
        change(&mut member);
        ClubChange::Member(Self::row(club, account, &member))
    }

    /// The changes that put `account`'s clubs in `order`, each at its index.
    fn reorder(&self, account: AccountId, order: &[ClubId]) -> Vec<ClubChange> {
        let mut changes = Vec::new();
        for (index, &id) in order.iter().enumerate() {
            let club = &self.clubs[&id];
            let position = i64::try_from(index).unwrap_or(i64::MAX);
            if club.members[&account].position != position {
                changes.push(Self::changed(club, account, |m| m.position = position));
            }
        }
        changes
    }

    /// Whether `name` passes the name rule: 1 to `name_most` of `[A-Za-z0-9 ]`, a letter or digit
    /// among them (FACT the card prompt's rule, `0x141351bd0`).
    fn named(&self, name: &str) -> Ruled<String> {
        let name = name.trim();
        let fits = name.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ');
        let length = name.chars().count();
        if !fits || !(1..=self.data.name_most).contains(&length) {
            return Err(ClubRefusal::BadName);
        }
        Ok(name.to_owned())
    }

    /// Whether a club but `besides` holds `name` as its name or its world's text ID, its case
    /// ignored: `/joinworld` finds one club by either (`SetWorldTextId`).
    fn taken(&self, name: &str, besides: Option<ClubId>) -> bool {
        let holds = |held: &str| held.eq_ignore_ascii_case(name);
        (self.clubs.values()).any(|club| {
            Some(club.id) != besides
                && (holds(&club.name) || club.world_text_id.as_deref().is_some_and(holds))
        })
    }

    /// What `command` by `actor` at `now` changes, or why it is refused (module docs).
    ///
    /// # Errors
    ///
    /// The [`ClubRefusal`] its rule gives.
    pub fn plan(&self, actor: AccountId, command: Command, now: i64) -> Ruled<Plan> {
        let mut plan = Plan {
            by: Some(actor),
            at: now,
            ..Plan::default()
        };
        let data = &self.data;
        // Each request's log entry (module `log`), at the request's time.
        let at = now.saturating_mul(1_000);
        match command {
            Command::Create {
                name,
                card,
                by_card,
            } => {
                let kind = card.ok_or(ClubRefusal::NoCard)?;
                let name = self.named(&name)?;
                if self.taken(&name, None) {
                    return Err(ClubRefusal::NameTaken);
                }
                let held = self.count_of(actor) + 1;
                let primary = self.primary_of(actor);
                if held > data.clubs_most {
                    return Err(ClubRefusal::TooManyClubs);
                }
                if held == data.clubs_most && primary.is_none() {
                    return Err(ClubRefusal::NeedPrimary);
                }
                if by_card {
                    plan.lines
                        .push(lines::Line::with(lines::CREATED_BY_CARD, name.clone()));
                } else {
                    plan.say(lines::CREATED);
                }
                plan.create = Some(NewClub {
                    name,
                    kind: kind.value(),
                    creator: actor,
                    primary: primary.is_none(),
                    position: self.next_position(actor, None),
                    joined_at: now,
                    template: data.world.template,
                });
                plan.badges.insert(actor);
            }
            Command::Invite { club, target } => {
                let (found, _) = self.holding(club, actor, Permission::Invite)?;
                let (account, name) = match target {
                    Invitee::Online { account, name } => (account, name),
                    Invitee::Offline => return Err(ClubRefusal::TargetOffline),
                    Invitee::Unknown => return Err(ClubRefusal::TargetNotFound),
                };
                match found.members.get(&account) {
                    Some(member) if member.rank == Rank::INVITED => {
                        return Err(ClubRefusal::AlreadyInvited);
                    }
                    Some(_) => return Err(ClubRefusal::AlreadyMember),
                    None => {}
                }
                if found.blocked.contains(&account) {
                    return Err(ClubRefusal::Blocked);
                }
                if found.count() >= data.members_most {
                    return Err(ClubRefusal::ClubFull);
                }
                let held = self.count_of(account) + 1;
                if held > data.clubs_most {
                    return Err(ClubRefusal::TargetTooManyClubs);
                }
                if held == data.clubs_most && self.primary_of(account).is_none() {
                    return Err(ClubRefusal::TargetNeedsPrimary);
                }
                let last = self.invited_at.get(&(club, account));
                if last.is_some_and(|&at| now < at.saturating_add(data.invite_cooldown_s)) {
                    return Err(ClubRefusal::Cooldown);
                }
                let invite = Member {
                    name,
                    rank: Rank::INVITED,
                    joined_at: now,
                    join_chat: true,
                    position: self.next_position(account, None),
                    primary: false,
                    power_rank: 0,
                    last_online: None,
                };
                plan.changes
                    .push(ClubChange::Member(Self::row(found, account, &invite)));
                plan.touched.insert(club);
                let invited = LogKind::MemberInvited.at(at).by(actor).on(account);
                self.log(&mut plan, club, invited);
                let event = MemberEvent {
                    kind: MemberEvent::INVITED,
                    account,
                    name: invite.name.clone(),
                    rank: Rank::INVITED,
                };
                plan.member_event(club, event);
                plan.say(lines::INVITE_SENT);
            }
            Command::Accept { club } => {
                let found = self.live(club)?;
                match found.members.get(&actor) {
                    Some(member) if member.rank == Rank::INVITED => {}
                    Some(_) => return Err(ClubRefusal::AlreadyMember),
                    None => return Err(ClubRefusal::NotInvited),
                }
                let primary = self.primary_of(actor);
                if self.count_of(actor) >= data.clubs_most && primary.is_none() {
                    return Err(ClubRefusal::NeedPrimary);
                }
                let position = self.next_position(actor, Some(club));
                plan.changes.push(Self::changed(found, actor, |m| {
                    m.rank = data.joined_rank;
                    m.joined_at = now;
                    m.position = position;
                    m.primary = primary.is_none();
                }));
                plan.touched.insert(club);
                plan.badges.insert(actor);
                self.log(&mut plan, club, LogKind::MemberAdded.at(at).by(actor));
                let event = MemberEvent {
                    kind: MemberEvent::JOINED,
                    account: actor,
                    name: found.members.get(&actor).and_then(|m| m.name.clone()),
                    rank: data.joined_rank,
                };
                plan.member_event(club, event);
                plan.say(lines::ACCEPTED);
            }
            Command::Decline { club } => {
                let found = self.live(club)?;
                if found.members.get(&actor).map(|m| m.rank) != Some(Rank::INVITED) {
                    return Err(ClubRefusal::NotInvited);
                }
                plan.changes.push(ClubChange::RemoveMember {
                    club,
                    account: actor,
                });
                plan.touched.insert(club);
                plan.removed.push((club, actor));
            }
            Command::Leave { club } => {
                let found = self.live(club)?;
                let leaving = found.members.get(&actor).ok_or(ClubRefusal::NotMember)?;
                if leaving.rank == Rank::MASTER {
                    // The highest other member, then the earliest joined, then the lowest id; one
                    // holding PresidentialCandidate first.
                    let heir = |candidates: bool| {
                        (found.members.iter())
                            .filter(|&(&account, m)| account != actor && m.rank.is_member())
                            .filter(|&(_, m)| {
                                let held = found.permissions(data, m.rank);
                                !candidates || held.has(Permission::PresidentialCandidate)
                            })
                            .min_by_key(|&(&account, m)| {
                                (std::cmp::Reverse(m.rank), m.joined_at, account)
                            })
                            .map(|(&account, _)| account)
                    };
                    let Some(heir) = heir(true).or_else(|| heir(false)) else {
                        return Ok(Self::disbanding(plan, found));
                    };
                    plan.changes
                        .push(Self::changed(found, heir, |m| m.rank = Rank::MASTER));
                }
                plan.changes.push(ClubChange::RemoveMember {
                    club,
                    account: actor,
                });
                plan.touched.insert(club);
                plan.removed.push((club, actor));
                plan.badges.insert(actor);
                self.log(&mut plan, club, LogKind::MemberLeft.at(at).by(actor));
            }
            Command::Kick { club, target } => {
                let (found, standing) = self.place(club, actor)?;
                let member = found
                    .members
                    .get(&target)
                    .ok_or(ClubRefusal::TargetNotMember)?;
                let may = standing.has(Permission::Kick)
                    || (member.rank == Rank::INVITED && standing.has(Permission::Invite));
                if !may {
                    return Err(ClubRefusal::NoPermission);
                }
                if member.rank >= standing.rank {
                    return Err(ClubRefusal::RankTooLow);
                }
                plan.changes.push(ClubChange::RemoveMember {
                    club,
                    account: target,
                });
                plan.touched.insert(club);
                plan.removed.push((club, target));
                plan.badges.insert(target);
                let kicked = LogKind::MemberKicked.at(at).by(actor).on(target);
                self.log(&mut plan, club, kicked);
                plan.say(lines::KICKED);
            }
            Command::SetRank {
                club,
                target,
                rank,
                way,
            } => {
                let (found, standing) = self.place(club, actor)?;
                let member = (found.members.get(&target))
                    .filter(|m| m.rank >= Rank::INITIATE)
                    .ok_or(ClubRefusal::TargetNotMember)?;
                let current = member.rank.get();
                let asked = match (rank, way) {
                    (Some(rank), _) => rank,
                    (None, RankWay::Promote) => current + 1,
                    (None, RankWay::Demote) => current.saturating_sub(1),
                    (None, RankWay::Set) => return Err(ClubRefusal::BadRank),
                };
                let new = Rank::new(asked).ok_or(ClubRefusal::BadRank)?;
                if new == member.rank {
                    return Err(ClubRefusal::AlreadyRank);
                }
                let up = new > member.rank;
                if (up && way == RankWay::Demote) || (!up && way == RankWay::Promote) {
                    return Err(ClubRefusal::BadRank);
                }
                let needed = if up {
                    Permission::Promote
                } else {
                    Permission::Demote
                };
                if !standing.has(needed) {
                    return Err(ClubRefusal::NoPermission);
                }
                if member.rank >= standing.rank {
                    return Err(ClubRefusal::RankTooLow);
                }
                let hand_over = up && new == Rank::MASTER && standing.rank == Rank::MASTER;
                if up && new >= standing.rank && !hand_over {
                    return Err(ClubRefusal::BadRank);
                }
                if !up && new < data.demote_floor {
                    return Err(ClubRefusal::BadRank);
                }
                if hand_over {
                    plan.changes
                        .push(Self::changed(found, actor, |m| m.rank = Rank::LEADER));
                }
                plan.changes
                    .push(Self::changed(found, target, |m| m.rank = new));
                plan.touched.insert(club);
                let kind = if up {
                    LogKind::MemberPromoted
                } else {
                    LogKind::MemberDemoted
                };
                self.log(&mut plan, club, kind.at(at).by(actor).on(target));
                if hand_over {
                    let stepped = LogKind::MemberDemoted.at(at).by(actor).on(actor);
                    self.log(&mut plan, club, stepped);
                }
                plan.say(if up { lines::PROMOTED } else { lines::DEMOTED });
            }
            Command::Disband { club } => {
                let (found, standing) = self.place(club, actor)?;
                if standing.rank != Rank::MASTER {
                    return Err(ClubRefusal::NoPermission);
                }
                return Ok(Self::disbanding(plan, found));
            }
            Command::Rename { club, name } => {
                let (found, standing) = self.place(club, actor)?;
                if standing.rank != Rank::MASTER {
                    return Err(ClubRefusal::NoPermission);
                }
                let name = self.named(&name)?;
                if self.taken(&name, Some(club)) {
                    return Err(ClubRefusal::NameTaken);
                }
                let renamed = LogKind::NameChanged.at(at).by(actor).text(name.clone());
                plan.changes.push(ClubChange::Rename { club, name });
                plan.touched.insert(club);
                self.log(&mut plan, club, renamed);
                plan.badges.extend(
                    (found.members.iter())
                        .filter(|(_, m)| m.primary)
                        .map(|(&account, _)| account),
                );
                plan.say(lines::RENAMED);
            }
            Command::MakePrimary { club } => {
                let old = self.primary_of(actor);
                if let Some(club) = club {
                    let found = self.live(club)?;
                    if !self.rank_in(club, actor).is_member() {
                        return Err(ClubRefusal::NotMember);
                    }
                    if old == Some(club) {
                        return Err(ClubRefusal::AlreadyPrimary);
                    }
                    self.primary_wait(actor, now)?;
                    if let Some(old) = old {
                        plan.changes
                            .push(Self::changed(&self.clubs[&old], actor, |m| {
                                m.primary = false
                            }));
                    }
                    plan.changes
                        .push(Self::changed(found, actor, |m| m.primary = true));
                } else {
                    let old = old.ok_or(ClubRefusal::AlreadyPrimary)?;
                    if self.count_of(actor) >= data.clubs_most {
                        return Err(ClubRefusal::NeedPrimary);
                    }
                    self.primary_wait(actor, now)?;
                    plan.changes
                        .push(Self::changed(&self.clubs[&old], actor, |m| {
                            m.primary = false
                        }));
                }
                plan.badges.insert(actor);
            }
            Command::ShowLast { club } => {
                self.place(club, actor)?;
                let mut order = self.clubs_of(actor);
                order.retain(|&id| id != club);
                order.push(club);
                plan.changes = self.reorder(actor, &order);
                plan.badges.insert(actor);
            }
            Command::ShowEarlier { club } => {
                self.place(club, actor)?;
                let mut order = self.clubs_of(actor);
                if let Some(index) = order.iter().position(|&id| id == club).filter(|&i| i > 0) {
                    order.swap(index - 1, index);
                }
                plan.changes = self.reorder(actor, &order);
                plan.badges.insert(actor);
            }
            Command::SetMotd { club, text } => {
                self.holding(club, actor, Permission::EditMotd)?;
                let motd: String = (text.trim().chars())
                    .filter(|c| !c.is_control())
                    .take(data.motd_most)
                    .collect();
                plan.changes.push(ClubChange::Motd { club, motd });
                plan.touched.insert(club);
                self.log(&mut plan, club, LogKind::MotdChanged.at(at).by(actor));
            }
            Command::SetJoinChat { club, on } => {
                let (found, _) = self.place(club, actor)?;
                plan.changes
                    .push(Self::changed(found, actor, |m| m.join_chat = on));
                plan.touched.insert(club);
            }
            Command::SetRankPermission {
                club,
                rank,
                permission,
                on,
            } => {
                let (found, standing) = self.holding(club, actor, Permission::EditPermissions)?;
                let rank = Self::editable_rank(standing, rank)?;
                let permission =
                    Permission::from_id(permission).ok_or(ClubRefusal::BadPermission)?;
                let held = found.permissions(data, rank);
                let now_held = held.with(permission, on);
                plan.changes.push(Self::rank_change(found, rank, |setting| {
                    setting.permissions = Some(now_held);
                }));
                plan.touched.insert(club);
                self.log_permissions(&mut plan, (club, actor, at), rank, held, now_held);
                let key = if on { lines::GRANTED } else { lines::TAKEN };
                plan.lines.push(lines::Line::with(key, permission.key()));
            }
            Command::ResetRankPermissions { club, rank } => {
                let (found, standing) = self.holding(club, actor, Permission::EditPermissions)?;
                // The Master resets its own rank too (OBSERVED: ranks 3 to 8 by a Master), to
                // the default, which keeps every permission.
                let rank = match Rank::new(rank) {
                    Some(Rank::MASTER) if standing.rank == Rank::MASTER => Rank::MASTER,
                    _ => Self::editable_rank(standing, rank)?,
                };
                let held = found.permissions(data, rank);
                plan.changes.push(Self::rank_change(found, rank, |setting| {
                    setting.permissions = None
                }));
                plan.touched.insert(club);
                let reset = LogKind::RankPermissionsReset.at(at).by(actor);
                self.log(&mut plan, club, reset.detail(rank.get().into()));
                let event = RankEvent {
                    rank: rank.get(),
                    permission: -1,
                    kind: RankEvent::RESET,
                };
                plan.rank_event(club, event);
                let default = data.default_permissions(rank);
                for gone in held.iter().filter(|&p| !default.has(p)) {
                    let event = RankEvent {
                        rank: rank.get(),
                        permission: gone.id().into(),
                        kind: RankEvent::REMOVED,
                    };
                    plan.rank_event(club, event);
                }
                plan.lines.push(lines::Line::with(lines::RESET, rank.key()));
            }
            Command::RankPermissions {
                club,
                rank,
                permissions,
                way,
            } => {
                let (found, standing) = self.holding(club, actor, Permission::EditPermissions)?;
                let rank = Self::editable_rank(standing, rank)?;
                let listed = (permissions.iter())
                    .map(|&id| Permission::from_id(id).ok_or(ClubRefusal::BadPermission))
                    .collect::<Ruled<Vec<_>>>()?;
                let before = found.permissions(data, rank);
                let held = match way {
                    ListWay::Add => listed.into_iter().fold(before, |set, p| set.with(p, true)),
                    ListWay::Remove => listed.into_iter().fold(before, |set, p| set.with(p, false)),
                    ListWay::Clear => Permissions::NONE,
                };
                plan.changes.push(Self::rank_change(found, rank, |setting| {
                    setting.permissions = Some(held);
                }));
                plan.touched.insert(club);
                self.log_permissions(&mut plan, (club, actor, at), rank, before, held);
                plan.say(lines::RANK_PERMISSIONS);
            }
            Command::SetRankName { club, rank, name } => {
                let (found, standing) = self.holding(club, actor, Permission::EditPermissions)?;
                let rank = Self::editable_rank(standing, rank)?;
                let name = match name.as_deref().map(str::trim) {
                    None | Some("") => None,
                    Some(name) => Some(self.named(name)?),
                };
                let named = LogKind::RankNameChanged.at(at).by(actor);
                let named = named.text(name.clone().unwrap_or_default());
                plan.changes.push(Self::rank_change(found, rank, |setting| {
                    setting.name = name
                }));
                plan.touched.insert(club);
                self.log(&mut plan, club, named.detail(rank.get().into()));
                plan.say(lines::RANK_NAME);
            }
            // The blocklist is the record's f19 (INFERRED), so its members are sent the club.
            Command::Block { club, target } => {
                let (found, _) = self.holding(club, actor, Permission::Blocklist)?;
                if found.members.contains_key(&target) {
                    return Err(ClubRefusal::CantBlockMember);
                }
                if found.blocked.contains(&target) {
                    return Err(ClubRefusal::AlreadyBlocked);
                }
                plan.changes.push(ClubChange::Block {
                    club,
                    account: target,
                });
                plan.touched.insert(club);
                plan.say(lines::BLOCKED);
            }
            Command::Unblock { club, target } => {
                let (found, _) = self.holding(club, actor, Permission::Blocklist)?;
                if !found.blocked.contains(&target) {
                    return Err(ClubRefusal::NotBlocked);
                }
                plan.changes.push(ClubChange::Unblock {
                    club,
                    account: target,
                });
                plan.touched.insert(club);
                plan.say(lines::UNBLOCKED);
            }
            // No answer: the client confirmed the opt-out itself (FACT
            // `$CmdClub_PortalsOptOut_Confirmation`); log 37 or 38.
            Command::SetHqAllowed { club, allowed } => {
                self.holding(club, actor, Permission::AccessControl)?;
                plan.changes.push(ClubChange::HqOptOut {
                    club,
                    out: !allowed,
                });
                let kind = if allowed {
                    LogKind::OptInToClubHq
                } else {
                    LogKind::OptOutOfClubHq
                };
                self.log(&mut plan, club, kind.at(at).by(actor));
            }
            Command::HqStatus { club } => {
                let (found, _) = self.place(club, actor)?;
                plan.say(if found.hq_opt_out {
                    lines::HQ_NOT_ALLOWED
                } else {
                    lines::HQ_ALLOWED
                });
            }
            Command::RenameWorld { club, name } => {
                let club = club.ok_or(ClubRefusal::NotClubWorld)?;
                let (found, _) = self.holding(club, actor, Permission::Terraform)?;
                let name = self.named(&name)?;
                // Log 3 names the world's new name, the club's when cleared (ours).
                let renamed = LogKind::WorldNameChanged
                    .at(at)
                    .by(actor)
                    .text(name.clone());
                let name = (name != found.name).then_some(name);
                plan.changes.push(ClubChange::WorldName { club, name });
                self.log(&mut plan, club, renamed);
            }
            // As `/renameworld` (ours); an empty one takes it away. No other club may hold it as
            // its text ID or its name ([`Book::taken`]).
            Command::SetWorldTextId { club, text } => {
                let (found, _) = self.holding(club, actor, Permission::Terraform)?;
                let text = if text.trim().is_empty() {
                    None
                } else {
                    let text = self.named(&text)?;
                    if self.taken(&text, Some(club)) {
                        return Err(ClubRefusal::NameTaken);
                    }
                    Some(text)
                };
                if text == found.world_text_id {
                    return Ok(plan);
                }
                let changed = LogKind::WorldTextIdChanged.at(at).by(actor);
                let changed = changed.text(text.clone().unwrap_or_default());
                plan.changes.push(ClubChange::WorldTextId { club, text });
                plan.touched.insert(club);
                self.log(&mut plan, club, changed);
            }
            Command::RestrictZone {
                club,
                zone,
                mask,
                level,
            } => {
                let found = self.zoning(club, actor, zone)?;
                if !zone_masks::ALL.contains(&mask) {
                    return Err(ClubRefusal::BadPermission);
                }
                let changed = Zone {
                    mask,
                    ..found.zone(zone)
                };
                plan.changes.push(Self::zone_change(club, zone, &changed));
                plan.zoned.insert((club, zone));
                let restricted = LogKind::of_mask(mask).at(at).by(actor);
                self.log(&mut plan, club, restricted.text(log::zone_text(zone)));
                plan.lines.push(lines::Line::with(lines::LEVEL_SET, level));
                plan.say(lines::level_needs(mask));
            }
            Command::SetZoneDamageable { club, zone, on } => {
                let changed = Zone {
                    damageable: on,
                    ..self.zoning(club, actor, zone)?.zone(zone)
                };
                plan.changes.push(Self::zone_change(club, zone, &changed));
                plan.zoned.insert((club, zone));
                let damage = LogKind::ZoneDamageableChanged.at(at).by(actor);
                let damage = damage.text(log::zone_text(zone)).detail(on.into());
                self.log(&mut plan, club, damage);
                plan.say(if on {
                    lines::DAMAGEABLE
                } else {
                    lines::IMPERVIOUS
                });
            }
            Command::SetZoneRestrictType {
                club,
                zone,
                by_account,
            } => {
                let changed = Zone {
                    by_account,
                    ..self.zoning(club, actor, zone)?.zone(zone)
                };
                plan.changes.push(Self::zone_change(club, zone, &changed));
                plan.zoned.insert((club, zone));
                // The detail is `KClubZoneRestrictionType`: 0 by account, 1 by rank (FACT).
                let typed = LogKind::ZoneRestrictionTypeChanged.at(at).by(actor);
                let typed = typed
                    .text(log::zone_text(zone))
                    .detail((!by_account).into());
                self.log(&mut plan, club, typed);
                plan.say(lines::RESTRICT_TYPE);
            }
            Command::SetZoneBuilder {
                club,
                zone,
                target,
                on,
            } => {
                let found = self.zoning(club, actor, zone)?;
                if !found.members.contains_key(&target) {
                    return Err(ClubRefusal::TargetNotMember);
                }
                plan.changes.push(ClubChange::Builder {
                    club,
                    zone,
                    account: target,
                    on,
                });
                plan.zoned.insert((club, zone));
                let builder = LogKind::ZonePlayerWhitelistChanged
                    .at(at)
                    .by(actor)
                    .on(target);
                let builder = builder.text(log::zone_text(zone)).detail(on.into());
                self.log(&mut plan, club, builder);
                plan.touched.insert(club);
                plan.say(lines::BUILDER);
            }
            // No answer but the club's state (OBSERVED 1); FixturePurchaseUpgrade, the rank that
            // pays the fixtures' upkeep, may set it (INFERRED).
            Command::SetFixtureAutoPay { club, on } => {
                self.holding(club, actor, Permission::FixturePurchaseUpgrade)?;
                plan.changes.push(ClubChange::FixtureAutoPay { club, on });
                plan.touched.insert(club);
                // Logs 44 and 45, the actor in f3 (OBSERVED 44).
                let kind = if on {
                    LogKind::FixtureAutopayEnabled
                } else {
                    LogKind::FixtureAutopayDisabled
                };
                self.log(&mut plan, club, kind.at(at).by(actor));
            }
        }
        Ok(plan)
    }

    /// What an admin's disband of `club` at `now` changes: a Master's disband, asked by no member.
    ///
    /// # Errors
    ///
    /// [`ClubRefusal::NoSuchClub`] for no live club.
    pub fn plan_disband(&self, club: ClubId, now: i64) -> Ruled<Plan> {
        let found = self.live(club)?;
        let plan = Plan {
            at: now,
            ..Plan::default()
        };
        Ok(Self::disbanding(plan, found))
    }

    /// The hand-over of `club` from an absent Master at `now` (Unix seconds), asked by no one;
    /// `None` when its Master is `online`, was online within `president_awol_s` (its roster's last
    /// time online, [`Member::last_online`]), or no member may take over (module docs). The old
    /// Master becomes a Leader (WIKI); a member with no last time online counts from `now`. Logs
    /// the heir's 9 MemberPromoted and the old Master's 10 MemberDemoted, by no actor (ours: which
    /// lines the official server writes is UNKNOWN).
    #[must_use]
    pub fn plan_awol(
        &self,
        club: ClubId,
        online: impl Fn(AccountId) -> bool,
        now: i64,
    ) -> Option<Plan> {
        let found = self.club(club)?;
        let awol = self.data.president_awol_s;
        let seen = |account: AccountId| {
            let last = (found.members.get(&account)).and_then(|member| member.last_online);
            match last {
                Some(at_ms) if !online(account) => at_ms.div_euclid(1000),
                _ => now,
            }
        };
        let gone = |account: AccountId| now.saturating_sub(seen(account)) >= awol;
        let (&master, _) = (found.members.iter()).find(|(_, m)| m.rank == Rank::MASTER)?;
        if awol <= 0 || !gone(master) {
            return None;
        }
        let heir = (found.members.iter())
            .filter(|&(&account, m)| account != master && m.rank.is_member() && !gone(account))
            .filter(|&(_, m)| {
                (found.permissions(&self.data, m.rank)).has(Permission::PresidentialCandidate)
            })
            .min_by_key(|&(&account, m)| (std::cmp::Reverse(m.rank), m.joined_at, account))
            .map(|(&account, _)| account)?;
        let mut plan = Plan {
            at: now,
            ..Plan::default()
        };
        plan.changes
            .push(Self::changed(found, master, |m| m.rank = Rank::LEADER));
        plan.changes
            .push(Self::changed(found, heir, |m| m.rank = Rank::MASTER));
        plan.touched.insert(club);
        let at = now.saturating_mul(1_000);
        self.log(&mut plan, club, LogKind::MemberPromoted.at(at).on(heir));
        self.log(&mut plan, club, LogKind::MemberDemoted.at(at).on(master));
        Some(plan)
    }

    /// `plan` with `club` disbanded: every member and invite told, every badge it showed changed.
    fn disbanding(mut plan: Plan, club: &Club) -> Plan {
        plan.changes.push(ClubChange::Disband { club: club.id });
        for &account in club.members.keys() {
            plan.removed.push((club.id, account));
            plan.badges.insert(account);
        }
        plan.touched.insert(club.id);
        plan
    }

    /// The club whose zone `zone` `account` may change: AccessControl, never a vault club's
    /// world, and a zone of its world's ([`crate::club_world::holds_zone`]).
    fn zoning(&self, club: ClubId, account: AccountId, zone: u32) -> Ruled<&Club> {
        let (found, _) = self.holding(club, account, Permission::AccessControl)?;
        if found.kind == ClubType::Storage {
            return Err(ClubRefusal::NoPermission);
        }
        if !crate::club_world::holds_zone(zone) {
            return Err(ClubRefusal::BadPermission);
        }
        Ok(found)
    }

    fn zone_change(club: ClubId, key: u32, zone: &Zone) -> ClubChange {
        ClubChange::Zone(ZoneRow {
            club,
            zone: key,
            mask: zone.mask,
            damageable: zone.damageable,
            by_account: zone.by_account,
        })
    }

    fn primary_wait(&self, account: AccountId, now: i64) -> Ruled<()> {
        let last = self.primary_at.get(&account);
        let cooldown = self.data.primary_cooldown_s;
        if last.is_some_and(|&at| cooldown > 0 && now < at.saturating_add(cooldown)) {
            return Err(ClubRefusal::PrimaryCooldown);
        }
        Ok(())
    }

    /// Logs a rank's permissions going from `before` to `after`, one entry and one f12 event for
    /// each permission granted (21) or taken (22), the permission in the count and the rank in
    /// the detail (OBSERVED, research3 §3).
    fn log_permissions(
        &self,
        plan: &mut Plan,
        (club, actor, at): (ClubId, AccountId, i64),
        rank: Rank,
        before: Permissions,
        after: Permissions,
    ) {
        for permission in Permission::ALL {
            let (was, is) = (before.has(permission), after.has(permission));
            if was == is {
                continue;
            }
            let (kind, event) = if is {
                (LogKind::RankPermissionsAdded, RankEvent::ADDED)
            } else {
                (LogKind::RankPermissionsRemoved, RankEvent::REMOVED)
            };
            let entry = kind.at(at).by(actor).count(permission.id().into());
            self.log(plan, club, entry.detail(rank.get().into()));
            let event = RankEvent {
                rank: rank.get(),
                permission: permission.id().into(),
                kind: event,
            };
            plan.rank_event(club, event);
        }
    }

    fn rank_change(club: &Club, rank: Rank, change: impl FnOnce(&mut RankSetting)) -> ClubChange {
        let mut setting = club.ranks[usize::from(rank.get())].clone();
        change(&mut setting);
        ClubChange::Rank(RankRow {
            club: club.id,
            rank: rank.get(),
            name: setting.name,
            permissions: setting.permissions.map(Permissions::bits),
        })
    }

    /// Applies `plan`'s changes, once the store holds them (a creation goes in by
    /// [`Book::insert`]).
    pub fn apply(&mut self, plan: &Plan) {
        for change in &plan.changes {
            self.apply_change(change, plan.at);
        }
        // Each changed club's f5 and f12 show this change's events alone (module `log`).
        for club in &plan.touched {
            if let Some(found) = self.clubs.get_mut(club) {
                let (members, ranks) = plan.events.get(club).cloned().unwrap_or_default();
                found.recent.replace(&members, &ranks);
            }
        }
    }

    fn apply_change(&mut self, change: &ClubChange, at: i64) {
        match change {
            ClubChange::Member(row) => {
                let Some(club) = self.clubs.get_mut(&row.club) else {
                    return;
                };
                let Some(member) = member_of_row(row) else {
                    return;
                };
                let before = club.members.insert(row.account, member.clone());
                let was = |test: fn(&Member) -> bool| before.as_ref().is_some_and(test);
                if member.rank == Rank::INVITED && !was(|b| b.rank == Rank::INVITED) {
                    self.invited_at.insert((row.club, row.account), at);
                }
                if was(|b| b.primary) != member.primary {
                    self.primary_at.insert(row.account, at);
                }
            }
            ClubChange::RemoveMember { club, account } => {
                if let Some(club) = self.clubs.get_mut(club)
                    && let Some(member) = club.members.remove(account)
                {
                    // Its log entries name it from the log's own names now.
                    club.log.names.insert(*account, member.name);
                }
            }
            ClubChange::Progress(row) => {
                if let Some(club) = self.clubs.get_mut(&row.club) {
                    club.progress = Progress::of_change(row);
                }
            }
            ClubChange::Log { row, kept } => {
                if let Some(club) = self.clubs.get_mut(&row.club) {
                    for account in [row.entry.actor, row.entry.target] {
                        let account = AccountId(account);
                        if let Some(member) = club.members.get(&account) {
                            club.log.names.insert(account, member.name.clone());
                        }
                    }
                    club.log.push(row.seq, row.entry.clone(), *kept);
                }
            }
            ClubChange::Rank(row) => {
                if let Some(club) = self.clubs.get_mut(&row.club)
                    && let Some(setting) = club.ranks.get_mut(usize::from(row.rank))
                {
                    *setting = RankSetting {
                        name: row.name.clone(),
                        permissions: row.permissions.map(Permissions::from_bits),
                    };
                }
            }
            ClubChange::Motd { club, motd } => {
                if let Some(club) = self.clubs.get_mut(club) {
                    club.motd.clone_from(motd);
                }
            }
            ClubChange::Rename { club, name } => {
                if let Some(club) = self.clubs.get_mut(club) {
                    club.name.clone_from(name);
                }
            }
            ClubChange::Block { club, account } => {
                if let Some(club) = self.clubs.get_mut(club) {
                    club.blocked.insert(*account);
                }
            }
            ClubChange::Unblock { club, account } => {
                if let Some(club) = self.clubs.get_mut(club) {
                    club.blocked.remove(account);
                }
            }
            ClubChange::Zone(row) => {
                if let Some(club) = self.clubs.get_mut(&row.club) {
                    let zone = club.zones.entry(row.zone).or_insert(Zone::DEFAULT);
                    zone.mask = row.mask;
                    zone.damageable = row.damageable;
                    zone.by_account = row.by_account;
                }
            }
            ClubChange::Builder {
                club,
                zone,
                account,
                on,
            } => {
                if let Some(club) = self.clubs.get_mut(club) {
                    let zone = club.zones.entry(*zone).or_insert(Zone::DEFAULT);
                    if *on {
                        zone.builders.insert(*account);
                    } else {
                        zone.builders.remove(account);
                    }
                }
            }
            ClubChange::FixtureAutoPay { club, on } => {
                if let Some(club) = self.clubs.get_mut(club) {
                    club.fixture_auto_pay = *on;
                }
            }
            ClubChange::Fixture(change) => {
                if let Some(club) = self.clubs.get_mut(&change.club()) {
                    club.fixtures.apply(change);
                }
            }
            ClubChange::HqOptOut { club, out } => {
                if let Some(club) = self.clubs.get_mut(club) {
                    club.hq_opt_out = *out;
                }
            }
            ClubChange::WorldName { club, name } => {
                if let Some(club) = self.clubs.get_mut(club) {
                    club.world_name.clone_from(name);
                }
            }
            ClubChange::WorldTextId { club, text } => {
                if let Some(club) = self.clubs.get_mut(club) {
                    club.world_text_id.clone_from(text);
                }
            }
            ClubChange::Disband { club } => {
                self.clubs.remove(club);
                self.invited_at.retain(|(id, _), _| id != club);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use libretrv_store::Actor;

    use super::*;
    use crate::data::Data;

    /// The club service's steps without its gate or its clients: the plan, the store, the book.
    fn ask(store: &mut Store, book: &mut Book, actor: AccountId, command: Command) -> Ruled<Plan> {
        ask_at(store, book, actor, command, 1_000)
    }

    fn ask_at(
        store: &mut Store,
        book: &mut Book,
        actor: AccountId,
        command: Command,
        now: i64,
    ) -> Ruled<Plan> {
        let plan = book.plan(actor, command, now)?;
        if let Some(new) = &plan.create {
            book.insert(store.clubs().create(Actor::server(), new).unwrap());
        }
        store
            .clubs()
            .write(Actor::server(), plan.by, &plan.changes)
            .unwrap();
        book.apply(&plan);
        Ok(plan)
    }

    fn create(name: &str) -> Command {
        let (name, card) = (name.to_owned(), Some(ClubType::World));
        Command::Create {
            name,
            card,
            by_card: true,
        }
    }

    fn invite(club: ClubId, account: AccountId) -> Command {
        let target = Invitee::Online {
            account,
            name: None,
        };
        Command::Invite { club, target }
    }

    fn rank(club: ClubId, target: AccountId, rank: u8, way: RankWay) -> Command {
        let rank = Some(rank);
        Command::SetRank {
            club,
            target,
            rank,
            way,
        }
    }

    /// A Master away `president_awol_s` by its roster's last time online (part D's) hands the
    /// club to a candidate online within that time, the old Master a Leader, logged 9 and 10 by no
    /// one; a Master online or seen within the time keeps it.
    #[test]
    fn an_absent_master_hands_the_club_to_a_candidate() {
        let mut store = Store::open_in_memory().unwrap();
        let operator = Actor::Admin { uid: 1, pid: 1 };
        let mut allow = |glyph: &str| store.accounts().allow(operator, glyph, None).unwrap().id;
        let [a, b] = ["zq-a", "zq-b"].map(&mut allow);
        let mut book = Book::new(Data::builtin().clubs().clone());
        let (store, book) = (&mut store, &mut book);
        ask(store, book, a, create("Zq Crew")).unwrap();
        let club = book.clubs_of(a)[0];
        ask(store, book, a, invite(club, b)).unwrap();
        ask(store, book, b, Command::Accept { club }).unwrap();
        let (day, now) = (86_400, 1_000 + 31 * 86_400);
        book.seen(a, None, Some(1_000_000));
        book.seen(b, None, Some((now - day) * 1_000));
        assert!(book.plan_awol(club, |account| account == a, now).is_none());

        let plan = book.plan_awol(club, |_| false, now).unwrap();
        book.apply(&plan);
        let found = book.club(club).unwrap();
        let ranks = (found.members[&a].rank, found.members[&b].rank);
        assert_eq!(ranks, (Rank::LEADER, Rank::MASTER));
        let logged: Vec<(u8, i64, i64)> = (found.log.entries.iter())
            .map(|(_, entry)| (entry.kind, entry.actor, entry.target))
            .collect();
        let (promoted, demoted) = (LogKind::MemberPromoted.id(), LogKind::MemberDemoted.id());
        assert!(logged.ends_with(&[(promoted, 0, b.0), (demoted, 0, a.0)]));
        assert!(
            book.plan_awol(club, |_| false, now).is_none(),
            "b was seen a day ago"
        );
    }

    /// `SetWorldTextId`: a rank with Terraform gives the club's world a text ID, logged 18 with
    /// it and kept over a reload; a rank without, a bad name and one another club holds as its
    /// name are refused; an empty one takes it away. No club is made or renamed onto a text ID,
    /// and a disbanded club's is free.
    #[test]
    fn a_club_world_takes_a_text_id_by_its_rules() {
        let mut store = Store::open_in_memory().unwrap();
        let operator = Actor::Admin { uid: 1, pid: 1 };
        let mut allow = |glyph: &str| store.accounts().allow(operator, glyph, None).unwrap().id;
        let [a, b, c] = ["zq-a", "zq-b", "zq-c"].map(&mut allow);
        let data = Data::builtin().clubs().clone();
        let mut book = Book::new(data.clone());
        let (store, book) = (&mut store, &mut book);
        ask(store, book, a, create("Zq Crew")).unwrap();
        ask(store, book, c, create("Zq Other")).unwrap();
        let club = book.clubs_of(a)[0];
        ask(store, book, a, invite(club, b)).unwrap();
        ask(store, book, b, Command::Accept { club }).unwrap();
        let text = |text: &str| Command::SetWorldTextId {
            club,
            text: text.to_owned(),
        };
        let refused =
            |store: &mut Store, book: &mut Book, actor, asked| ask(store, book, actor, asked).err();
        assert_eq!(
            refused(store, book, b, text("zqbase")),
            Some(ClubRefusal::NoPermission)
        );
        assert_eq!(
            refused(store, book, a, text("zq other")),
            Some(ClubRefusal::NameTaken)
        );
        assert_eq!(
            refused(store, book, a, text("zq_base!")),
            Some(ClubRefusal::BadName)
        );
        ask(store, book, a, text(" zqbase ")).unwrap();
        let logged = |book: &Book| {
            let entry = &book.club(club).unwrap().log.entries.back().unwrap().1;
            (entry.kind, entry.actor, entry.text.clone())
        };
        let changed = LogKind::WorldTextIdChanged.id();
        assert_eq!(logged(book), (changed, a.0, "zqbase".to_owned()));
        let reloaded = Book::load(store, data.clone()).unwrap();
        let held = reloaded.club(club).unwrap().world_text_id.clone();
        assert_eq!(held.as_deref(), Some("zqbase"));
        // Another club may not take it, its case aside.
        let other = book.clubs_of(c)[0];
        let taken = Command::SetWorldTextId {
            club: other,
            text: "ZQBASE".to_owned(),
        };
        assert_eq!(refused(store, book, c, taken), Some(ClubRefusal::NameTaken));

        let renamed = Command::Rename {
            club: other,
            name: "Zqbase".to_owned(),
        };
        assert_eq!(
            refused(store, book, c, renamed),
            Some(ClubRefusal::NameTaken)
        );
        let made = refused(store, book, b, create("ZQBASE"));
        assert_eq!(made, Some(ClubRefusal::NameTaken));

        ask(store, book, a, text("")).unwrap();
        assert_eq!(logged(book), (changed, a.0, String::new()));
        let reloaded = Book::load(store, data).unwrap();
        assert_eq!(reloaded.club(club).unwrap().world_text_id, None);

        ask(store, book, a, text("zqbase")).unwrap();
        ask(store, book, a, Command::Disband { club }).unwrap();
        let freed = Command::SetWorldTextId {
            club: other,
            text: "ZQBASE".to_owned(),
        };
        ask(store, book, c, freed).unwrap();
    }

    #[test]
    fn a_club_is_made_joined_ranked_and_left_by_its_rules() {
        let mut store = Store::open_in_memory().unwrap();
        let operator = Actor::Admin { uid: 1, pid: 1 };
        let mut allow = |glyph: &str| store.accounts().allow(operator, glyph, None).unwrap().id;
        let [a, b, c, d] = ["zq-a", "zq-b", "zq-c", "zq-d"].map(&mut allow);
        let mut book = Book::new(Data::builtin().clubs().clone());
        let (store, book) = (&mut store, &mut book);

        // Made by a card: its maker the Master, the club primary.
        let made = ask(store, book, a, create("Zq Crew")).unwrap();
        let named = lines::Line::with(lines::CREATED_BY_CARD, "Zq Crew".into());
        assert_eq!(made.lines, [named]);
        let club = book.clubs_of(a)[0];
        assert_eq!(book.standing(club, a).unwrap().rank, Rank::MASTER);
        assert_eq!(book.badge(a).primary, Some((club, "Zq Crew".into())));
        assert_eq!(
            ask(store, book, b, create("zq crew")),
            Err(ClubRefusal::NameTaken)
        );
        assert_eq!(
            ask(store, book, b, create("Zq_Crew")),
            Err(ClubRefusal::BadName)
        );

        // Invited, accepted: a Member, the club primary for a player with none.
        ask(store, book, a, invite(club, b)).unwrap();
        assert_eq!(book.standing(club, b).unwrap().rank, Rank::INVITED);
        assert_eq!(
            ask(store, book, a, invite(club, b)),
            Err(ClubRefusal::AlreadyInvited)
        );
        ask(store, book, b, Command::Accept { club }).unwrap();
        assert_eq!(book.standing(club, b).unwrap().rank, Rank::MEMBER);
        assert_eq!(book.badge(b).primary.map(|(id, _)| id), Some(club));

        // A fifth club needs a primary one; an invite to a player holding five is refused.
        for n in 1..=4 {
            ask(store, book, d, create(&format!("Zq D{n}"))).unwrap();
        }
        ask(store, book, d, Command::MakePrimary { club: None }).unwrap();
        assert_eq!(book.badge(d).primary, None);
        assert_eq!(
            ask(store, book, d, create("Zq D5")),
            Err(ClubRefusal::NeedPrimary)
        );
        // A primary club again only a day after the last change (WIKI 24 h).
        let first = book.clubs_of(d)[0];
        let primary = Command::MakePrimary { club: Some(first) };
        let early = ask_at(store, book, d, primary.clone(), 1_000 + 86_399);
        assert_eq!(early.unwrap_err(), ClubRefusal::PrimaryCooldown);
        ask_at(store, book, d, primary, 1_000 + 86_400).unwrap();
        ask(store, book, d, create("Zq D5")).unwrap();
        assert_eq!(
            ask(store, book, d, create("Zq D6")),
            Err(ClubRefusal::TooManyClubs)
        );
        assert_eq!(
            ask(store, book, a, invite(club, d)),
            Err(ClubRefusal::TargetTooManyClubs)
        );

        // Promotions stay below the promoter's own rank.
        ask(store, book, a, invite(club, c)).unwrap();
        ask(store, book, c, Command::Accept { club }).unwrap();
        ask(store, book, a, rank(club, b, 7, RankWay::Promote)).unwrap();
        let refused = ask(store, book, b, rank(club, c, 7, RankWay::Promote));
        assert_eq!(refused, Err(ClubRefusal::BadRank));
        ask(store, book, b, rank(club, c, 6, RankWay::Promote)).unwrap();
        let refused = ask(store, book, c, rank(club, b, 6, RankWay::Demote));
        assert_eq!(refused, Err(ClubRefusal::RankTooLow));

        // The Master's leave hands the club to a PresidentialCandidate first: here the Officer, once
        // the Leaders lose it and the Officers gain it.
        let candidate = Permission::PresidentialCandidate.id();
        for (rank, on) in [(7, false), (6, true)] {
            let permission = candidate;
            let command = Command::SetRankPermission {
                club,
                rank,
                permission,
                on,
            };
            ask(store, book, a, command).unwrap();
        }
        let left = ask(store, book, a, Command::Leave { club }).unwrap();
        assert_eq!(left.removed, [(club, a)]);
        assert_eq!(book.standing(club, c).unwrap().rank, Rank::MASTER);
        assert_eq!(book.standing(club, b).unwrap().rank, Rank::LEADER);

        // Then the highest member; the last member's leave disbands the club.
        ask(store, book, c, Command::Leave { club }).unwrap();
        assert_eq!(book.standing(club, b).unwrap().rank, Rank::MASTER);
        let last = ask(store, book, b, Command::Leave { club }).unwrap();
        assert_eq!(last.changes, [ClubChange::Disband { club }]);
        assert!(book.club(club).is_none());
        assert_eq!(
            Book::load(store, book.data().clone())
                .unwrap()
                .clubs()
                .count(),
            5
        );
    }
}
