//! Clubs on the wire. The client learns everything about a
//! club from one message, `CLUB_STATE` (0x0FCCE279): the whole [`CLUB_CLASS`] object, or that the
//! local player is out of it. It builds the club window, the roster, the invite prompt and its
//! `$ClubLog_*` lines from its cache itself (FACT `FUN_1402357c0`). A player's own 0x188 holds its
//! primary club and its club order; the others' view of it the primary club alone.
//!
//! | What | Form | Basis |
//! |---|---|---|
//! | [`club_state`] | `NET_NM {0: session, 1: CLUB_STATE {0: id, 1: Club, 2: false}}` on the AS | FACT the fields and their reading; INFERRED the carrier (the handler is registered with `NM_ACCOUNT_ID`'s); ours when |
//! | the `Club` object | f0 id, f1 name, f2 MOTD, f3 `[the club's world]`, f4 the members keyed by the social id of 0x00 s1 f3 (`{0: name, 1: rank, 2: social id, 4: 1 when online, 5: last online as a FILETIME, 8: join chat, 12: power rank, 14: Clubits donated}`), f5 and f12 the member and rank events of the club's last change, f6 the members online, f7 the log, f10 custom rank names, f11 the permissions of ranks 0 to 8, always nine, f13 the club type (0 a world club, 1 a vault club), f15 the experience within the level, f16 the level, f21 the day's experience, f23 the vault's Clubits, f24 the fixture places, f25 the daily cap, f27 auto-pay (part E, OBSERVED forms); every other field left out, its default (the reader resets the object first, FACT `FUN_140591870`) | FACT fields; OBSERVED f5, f6, f12, f13, f16, f21, f25, member f4 bit 0, f5, f12 and f14 (research3 §2); INFERRED f15; ours the whole object every time, member f2 and the key |
//! | the log, Club f7 | `{0: {sequence: entry}, 3: {account: {0: name}}, 4: {key: {0: string}}}`, each entry `{1: type, 2: time as a FILETIME, 3: actor, 4: target, 5: count, 7: its string's key, 8: detail}` written whole; f3 the names of the accounts the entries name that are not members, f4 their strings keyed from 1 | FACT the classes (`FUN_14059e0b0`); OBSERVED the forms (research3 §3); ours the string keys (any unique key reads, INFERRED) and raw keys for zigzag ones (the client reads both, FACT) |
//! | [`club_removed`] | `CLUB_STATE {0: id, 2: true}` | FACT |
//! | [`badge_body`], [`badge_delta`] | 0x188 f0 the primary club's name, f1 its id, f2 a timepoint of the last primary change (ms), f3 the club ids in order | FACT f0, f3; OBSERVED f0 with f1; ours f2 and f0's value |
//! | [`club_line`] | a `#INFO` system line on the AS, its text whole | ours |
//! | [`club_answer`] | `NET_NM {CHAT_MESSAGE {0: -65536, 7: key, 9: "#INFO", 11: [arguments]}}` on the AS | OBSERVED 1, the invite's accept (f7 the key by its length, `11: [""]`); ours for the other answers |
//! | [`club_notice`] | `WORLD_LOC_NOTIFICATION {1: key, 3: -65536, 4: [arguments]}` on the world connection, `4: []` with none | OBSERVED 30: a Club Card's, the permission grid's and `RestrictZone`'s answers |
//! | [`world_permissions_delta`] | the `worldpermissions` service's 0xE4 delta of one zone: f4 op 1 `{zone key: the record}`, the map's count after it, the record's fields at their defaults left out | OBSERVED 2, `RestrictZone`'s `{1: mask}`; INFERRED for the other zone changes |
//! | [`world_permissions_body`] | a club's world's `worldpermissions` service 0xE4: f4 `{zone key: ZonePermissionRecord {0: 1 ByRank or 0 ByAccount, 1: the mask, 2: {account: {0: account, 1: 1}} its builders, 3: damageable}}`, f0 and f1 always written (a record without f1 reads as mask 0, nobody); f0 and f3 empty, as every golden's | FACT the schema and the policy's reading (`FUN_1407ce160`, `FUN_1407ce680`, `FUN_1407ce7f0`; the builder record `FUN_14053ace0`); ours f1 the mask as `RestrictZone` sends it, and the builder record's f0 |
//! | [`ClubWorldServices`], [`club_entry_bodies`] | a club's world's services, each an entity of kind 0x36 holding the `gmworldinventory` service's 0x0: `clubchest` and `officerchest` (0x1A6 {s0 f0 the slots, s1 f0 [`STORAGE_TAG`], s2 f0 true for the officer chest, s2 f1 the slot count}, 0x34C {}), filled at each player's entry with the club's slots, whatever its rank, a move's change then the slots' delta to every player of the world (`crate::world::host`) and nothing at a chest's use; in a club's world, not a vault club's, a new club's `clubvault` (0x32E, 40 empty slots, s2 {0: 40, 1: 3,000}), `clubfixtures` (0x330, 100 slots holding the Rally of Heroes and the Trovian Clubit Union, s2 {0: 100}), `fixtureservice` (0x334, five groups of empty places, the fixture period) and `adventureservice` (0x344, five rows at their defaults; 0x340 empty); each player's entry shows the vault, fixtures and places as its club holds them ([`FixtureServices`]: the Clubits in vault slot 0 and the Union's cap, each fixture over its prefab with its 0x332 tier and paid-until time, each placed fixture's slot, origin, turns, tier blueprint and placer, the period from the last 11:00 UTC to the next Monday 11:00 UTC), and each change the three whole; [`hub_services_left_out`] | FACT the names, the components and the officer flag the window reads (`FUN_14073bdd0`, `FUN_14073bcf0`); OBSERVED the sets, the forms, the contents at entry (a member of two minutes was sent both chests filled), the deltas (4, none of the player's own move; none at the 2 uses) and the values of a new and a mature club (one vault club's and three club's worlds, 2026-12-05); INFERRED the lock and the period's start; ours the fixtures over their prefabs (the official sends them whole) and the whole bodies of a change |
//! | [`adventure_board_body`], [`adventure_row_delta`], `Club` f20 | the club's heroes (`libretrv_world::club_heroes`): the `adventureservice` 0x344 f0 row per Hero Rally Point `{0: hero entity, 1: prefab, 2: its batch's roll, 3: its coming, 4: 0, 5: 0, 6: its stay in s, 7: true, 8: its cell's floor centre, 9: yaw, 10: the summoner}`, a point with none at the defaults, f1 and f2 empty, at entry and as a row's delta after a change; `Club` f20 one `NpcInfo {0: prefab, 1: its coming, 2: 0, 3: 0, 4: its batch's roll, 5: its stay in s}` per hero in point order | OBSERVED 1 (a mature club's five rows and its f20, research3); INFERRED row n is point n and f10 the summoner; ours f1 empty (the mature world's held 103 earlier heroes' ids) |
//! | [`club_channel_joined`], [`club_channel_left`] | `CHANNEL_JOIN {0: "\|club<id>", 1: the club's name}`, `NM_CHANNEL_LEFT {0: "\|club<id>"}` in `NET_NM` on the AS | FACT the `\|club` prefix makes a class-3 channel, tied to its club by its display string as a club name (`FUN_1403011c0`, `FUN_140233970`); ours the id after the prefix and f1 the name |

use libretrv_codec::RawMessage;
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_entity::{Body, BuildError, Delta, Obj, ObjectBuilder, UpdateBuilder, Val};
use libretrv_store::AccountId;
use libretrv_world::chests::ChestKind;
use libretrv_world::club_fixtures::Fixtures;
use libretrv_world::club_heroes::BoardRow;
use libretrv_world::clubs::{Badge, Club, ClubData, ClubId, ClubType, Rank, Recent, Zone};

use super::{account_name, entity_update, net_nm, system_line};

/// The club object's class in the component schema (FACT, the exe's class "Club").
pub const CLUB_CLASS: &str = "Club";

/// A member's class, Club f4's element.
pub const MEMBER_CLASS: &str = "ClubMember";

/// A custom rank name's class, Club f10's element.
pub const RANK_NAME_CLASS: &str = "ClubRankName";

/// A rank's permissions' class, Club f11's element (FACT, the exe's name).
pub const RANK_PERMISSIONS_CLASS: &str = "RankPermissions";

/// The player's club membership component (FACT, index 196).
pub const CLUB_COMPONENT: u64 = 0x188;

/// Member f4's online bit (FACT, `/club list`).
pub const ONLINE: i64 = 1;

/// Club f13 of a vault club (INFERRED the club type; the window shows the name otherwise when
/// it is 1, FACT).
pub const VAULT_CLUB: i64 = 1;

/// The log's class, Club f7 (FACT, visitor `FUN_1405990f0`).
pub const LOG_CLASS: &str = "class_140597910";

/// A log entry's class, Club f7.f0's element (FACT, visitor `FUN_14059e0b0`).
pub const LOG_ENTRY_CLASS: &str = "class_14059ab70";

/// A log name's class, Club f7.f3's element.
pub const LOG_NAME_CLASS: &str = "class_140597b20";

/// A log string's class, Club f7.f4's element.
pub const LOG_STRING_CLASS: &str = "class_140597c10";

/// A member event's class, Club f5's element.
pub const MEMBER_EVENT_CLASS: &str = "class_14058cad0";

/// A rank permission event's class, Club f12's element.
pub const RANK_EVENT_CLASS: &str = "class_14058cc60";

/// Club f13 of a world club (OBSERVED, three clubs).
pub const WORLD_CLUB: i64 = 0;

/// The milliseconds from 1601-01-01 to the Unix epoch.
const FILETIME_EPOCH_MS: i64 = 11_644_473_600_000;

/// A Unix time in ms as a Windows FILETIME, the log's times and a member's last time online
/// (OBSERVED, research3 §3).
#[must_use]
pub const fn filetime(unix_ms: i64) -> i64 {
    unix_ms
        .saturating_add(FILETIME_EPOCH_MS)
        .saturating_mul(10_000)
}

/// The ranks Club f11 holds, 0 to 8: the client indexes it by a member's rank without a bounds
/// check (FACT `FUN_140590ac0`), so it always holds all nine.
pub const RANKS: u8 = 9;

const IN_SCHEMA: &str = "the club classes are in the component schema";

/// The club object `club` as `CLUB_STATE` f1 carries it: `data` gives the ranks' default
/// permissions, `online` whether a member is in a world, and `world` is the club world's wire id
/// (module docs).
#[must_use]
pub fn club_object(
    club: &Club,
    data: &ClubData,
    online: impl Fn(AccountId) -> bool,
    world: i64,
) -> Vec<u8> {
    // Ours: the key is the local account id, the social id trvd sends in 0x00 s1 f3.
    let members = club.members.iter().map(|(&account, member)| {
        let key = u64::try_from(account.0).unwrap_or_default();
        let name = account_name(member.name.as_deref(), account.0);
        let mut entry = ObjectBuilder::new(MEMBER_CLASS).expect(IN_SCHEMA);
        entry
            .set(0, Val::Str(name))
            .expect(IN_SCHEMA)
            .set(1, Val::Int(member.rank.get().into()))
            .expect(IN_SCHEMA)
            // f2 the account, f4's online bit.
            .set(2, Val::I64(account.0))
            .expect(IN_SCHEMA)
            .set(4, Val::Int(if online(account) { ONLINE } else { 0 }))
            .expect(IN_SCHEMA)
            .set(8, Val::Bool(member.join_chat))
            .expect(IN_SCHEMA)
            .set(12, Val::Int(member.power_rank))
            .expect(IN_SCHEMA)
            // f14 the Clubits donated (part E).
            .set(
                14,
                Val::Int(*club.fixtures.donations.get(&account).unwrap_or(&0)),
            )
            .expect(IN_SCHEMA);
        if let Some(at) = member.last_online {
            entry.set(5, Val::I64(filetime(at))).expect(IN_SCHEMA);
        }
        (key, entry.into_val())
    });
    let members_online = (club.members.keys())
        .filter(|&&account| online(account))
        .count();
    let names = (0..RANKS).filter_map(|rank| {
        let name = club.ranks[usize::from(rank)].name.clone()?;
        let mut entry = ObjectBuilder::new(RANK_NAME_CLASS).expect(IN_SCHEMA);
        entry.set(0, Val::Str(name)).expect(IN_SCHEMA);
        Some((u64::from(rank), entry.into_val()))
    });
    // Each rank's list in its order (OBSERVED, `ClubData::permission_order`).
    let ranks = (0..RANKS).map(|rank| {
        let held = Rank::new(rank).map(|rank| club.permission_ids(data, rank));
        let ids = held
            .into_iter()
            .flatten()
            .map(|id| Val::Int(id.into()))
            .collect();
        let mut entry = ObjectBuilder::new(RANK_PERMISSIONS_CLASS).expect(IN_SCHEMA);
        entry.set(0, Val::List(ids)).expect(IN_SCHEMA);
        entry.into_val()
    });
    let mut object = ObjectBuilder::new(CLUB_CLASS).expect(IN_SCHEMA);
    object
        .set(0, Val::I64(club.id.0))
        .expect(IN_SCHEMA)
        .set(1, Val::Str(club.name.clone()))
        .expect(IN_SCHEMA)
        .set(2, Val::Str(club.motd.clone()))
        .expect(IN_SCHEMA)
        .set(3, Val::List(vec![Val::I64(world)]))
        .expect(IN_SCHEMA)
        .set(4, Val::Map(members.collect()))
        .expect(IN_SCHEMA)
        // f8 beside f3: its world's text ID, which `/club list` shows (FACT the client reads at most
        // five, `FUN_140590860`; INFERRED that each is f3's world's).
        .set(
            8,
            Val::List(club.world_text_id.iter().cloned().map(Val::Str).collect()),
        )
        .expect(IN_SCHEMA)
        .set(10, Val::Map(names.collect()))
        .expect(IN_SCHEMA)
        .set(11, Val::List(ranks.collect()))
        .expect(IN_SCHEMA);
    let kind = if club.kind == ClubType::Storage {
        VAULT_CLUB
    } else {
        WORLD_CLUB
    };
    let progress = &club.progress;
    let today = progress.today_at(crate::tower::now_ms());
    let (events, rank_events) = recent_events(&club.recent);
    object
        .set(5, Val::Map(events))
        .expect(IN_SCHEMA)
        .set(
            6,
            Val::Int(i64::try_from(members_online).unwrap_or(i64::MAX)),
        )
        .expect(IN_SCHEMA)
        .set(7, log_object(club, data))
        .expect(IN_SCHEMA)
        .set(12, Val::Map(rank_events))
        .expect(IN_SCHEMA)
        .set(13, Val::Int(kind))
        .expect(IN_SCHEMA)
        .set(15, Val::Int(progress.experience))
        .expect(IN_SCHEMA)
        .set(16, Val::Int(progress.level.into()))
        .expect(IN_SCHEMA)
        .set(21, Val::Int(today))
        .expect(IN_SCHEMA)
        .set(25, Val::Bool(data.experience.capped))
        .expect(IN_SCHEMA);
    // Part E: a club world's vault, fixture places and auto-pay (`fixture_fields`); a vault
    // club has no fixtures.
    if club.kind != ClubType::Storage {
        for (num, value) in fixture_fields(club, unix_ms()) {
            object.set(num, value).expect(IN_SCHEMA);
        }
    }
    // f20, the heroes at its Rally (module docs).
    if !club.heroes.is_empty() {
        let heroes = club.heroes.values().map(|hero| {
            let mut info = ObjectBuilder::new(NPC_INFO_CLASS).expect(IN_SCHEMA);
            info.set(0, Val::Str(hero.prefab.clone()))
                .and_then(|info| info.set(1, timepoint(hero.summoned_ms)))
                .and_then(|info| info.set(2, Val::F32(0.0)))
                .and_then(|info| info.set(3, Val::F32(0.0)))
                .and_then(|info| info.set(4, timepoint(hero.rolled_ms)))
                .and_then(|info| info.set(5, Val::F32(hero.stay_s as f32)))
                .expect(IN_SCHEMA);
            info.into_val()
        });
        object
            .set(20, Val::List(heroes.collect()))
            .expect(IN_SCHEMA);
    }
    // f19: the blocked accounts (INFERRED the blocklist: none is a member, OBSERVED 1 club of 11).
    if !club.blocked.is_empty() {
        let blocked = club.blocked.iter().map(|account| Val::I64(account.0));
        object
            .set(19, Val::List(blocked.collect()))
            .expect(IN_SCHEMA);
    }
    object.encode()
}

/// Now, Unix milliseconds.
fn unix_ms() -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.map_or(0, |now| i64::try_from(now.as_millis()).unwrap_or(i64::MAX))
}

/// The record's fixture fields of `club` at `now` (Unix ms; OBSERVED forms, research3): f23 the
/// vault's Clubits; f24 per `KFixtureType` the places its level opens, each `{0: tier, 1: paid
/// until (ms), 2: the fixture's prefab, 3: its type's rent multiplier}`, an empty one `{0: 0, 1:
/// 0, 2: "", 3: 1.0}`; f27 auto-pay.
fn fixture_fields(club: &Club, now: i64) -> [(u64, Val); 3] {
    use libretrv_world::club_fixtures::{self, kind};
    let fixtures = &club.fixtures;
    let (table, level) = (club_fixtures::data(), club_fixtures::club_level(club));
    let groups = (0..kind::COUNT).map(|group| {
        let kind = u8::try_from(group).unwrap_or(0);
        let open = (0..table.places[group].len()).filter_map(|index| u8::try_from(index).ok());
        let open = open.filter(|&index| table.open(kind, index, level));
        let rows = open.map(|index| {
            let row = match fixtures.at_place(kind, index) {
                Some((_, owned)) => Obj::new()
                    .with(0, Val::Int(owned.tier.into()))
                    .with(1, Val::I64(fixtures.shown_until(owned, now)))
                    .with(2, Val::Str(owned.prefab.clone()))
                    .with(3, Val::F32(fixtures.multiplier(kind))),
                None => Obj::new()
                    .with(0, Val::Int(0))
                    .with(1, Val::I64(0))
                    .with(2, Val::Str(String::new()))
                    .with(3, Val::F32(1.0)),
            };
            Val::Obj(row)
        });
        Val::Obj(Obj::new().with(0, Val::List(rows.collect())))
    });
    [
        (23, Val::Int(fixtures.clubits)),
        (24, Val::List(groups.collect())),
        (27, Val::Bool(club.fixture_auto_pay)),
    ]
}

/// A map field's entries, by key.
type Entries = Vec<(u64, Val)>;

/// Club f5 and f12: the events of the club's last change (libretrv_world::clubs::Recent).
fn recent_events(recent: &Recent) -> (Entries, Entries) {
    let members = (recent.members.iter()).map(|(key, event)| {
        let name = account_name(event.name.as_deref(), event.account.0);
        let entry = Obj::new()
            .with(0, Val::Int(event.kind))
            .with(1, Val::I64(event.account.0))
            .with(2, Val::Str(name))
            .with(3, Val::Int(event.rank.get().into()));
        (*key, Val::Obj(entry))
    });
    let ranks = (recent.ranks.iter()).map(|(key, event)| {
        let entry = Obj::new()
            .with(0, Val::Int(event.rank.into()))
            .with(1, Val::Int(event.permission))
            .with(2, Val::Int(event.kind));
        (*key, Val::Obj(entry))
    });
    (members.collect(), ranks.collect())
}

/// Club f7, the log (module docs): the newest `log.shown` entries, the names of the accounts
/// they name that are not members, and their strings.
fn log_object(club: &Club, data: &ClubData) -> Val {
    let mut strings: Vec<&str> = Vec::new();
    let mut named = std::collections::BTreeSet::new();
    let entries = club.log.shown(data.log.shown).map(|(seq, entry)| {
        // Key 0 is no string: an entry's f7 defaults to it.
        let key = if entry.text.is_empty() {
            0
        } else if let Some(at) = strings.iter().position(|text| *text == entry.text) {
            at + 1
        } else {
            strings.push(&entry.text);
            strings.len()
        };
        for account in [entry.actor, entry.target] {
            if account != 0 && !club.members.contains_key(&AccountId(account)) {
                named.insert(account);
            }
        }
        let record = Obj::new()
            .with(1, Val::Int(entry.kind.into()))
            .with(2, Val::I64(filetime(entry.at_ms)))
            .with(3, Val::I64(entry.actor))
            .with(4, Val::I64(entry.target))
            .with(5, Val::Int(entry.count))
            .with(7, Val::Int(i64::try_from(key).unwrap_or(0)))
            .with(8, Val::Int(entry.detail));
        (seq.cast_unsigned(), Val::Obj(record))
    });
    let entries: Entries = entries.collect();
    let names = named.into_iter().map(|account| {
        let name = club.log.names.get(&AccountId(account)).cloned().flatten();
        let name = account_name(name.as_deref(), account);
        (
            account.cast_unsigned(),
            Val::Obj(Obj::new().with(0, Val::Str(name))),
        )
    });
    let strings = strings.into_iter().enumerate().map(|(at, text)| {
        let entry = Obj::new().with(0, Val::Str(text.to_owned()));
        ((at + 1) as u64, Val::Obj(entry))
    });
    let mut log = ObjectBuilder::new(LOG_CLASS).expect(IN_SCHEMA);
    log.set(0, Val::Map(entries))
        .expect(IN_SCHEMA)
        .set(3, Val::Map(names.collect()))
        .expect(IN_SCHEMA)
        .set(4, Val::Map(strings.collect()))
        .expect(IN_SCHEMA);
    log.into_val()
}

/// `club`'s state for the client of the AS connection `connection` (module docs).
#[must_use]
pub fn club_state(
    connection: u64,
    club: &Club,
    data: &ClubData,
    online: impl Fn(AccountId) -> bool,
    world: i64,
) -> RawMessage {
    let state = wire::ClubState {
        club_id: Some(club.id.0),
        club: Some(club_object(club, data, online, world).into()),
        removed: Some(false),
        ..wire::ClubState::default()
    };
    net_nm(connection, state)
}

/// That the local player is out of `club`: `CLUB_STATE {0: club, 2: true}` (FACT: the client
/// drops the club and its chat and prints `$Club_LocalPlayerRemoved`).
#[must_use]
pub fn club_removed(connection: u64, club: ClubId) -> RawMessage {
    let state = wire::ClubState {
        club_id: Some(club.0),
        removed: Some(true),
        ..wire::ClubState::default()
    };
    net_nm(connection, state)
}

/// A club request's answer: one `#INFO` line (the official server's reply form is UNKNOWN; the
/// install's own `$ClubCommand_*` text, which the exe does not hold, FACT).
#[must_use]
pub fn club_line(connection: u64, text: &str) -> RawMessage {
    system_line(connection, text)
}

/// What a club chat channel's name starts with: the client takes every channel so named for a
/// club's, class 3 (FACT `FUN_1403011c0`).
pub const CLUB_CHANNEL_PREFIX: &str = "|club";

/// A club request's answer as an `#INFO` line: the install key `key` in f7, which the client
/// shows in its language, and `args` in f11, `[""]` for none (OBSERVED, the invite's accept).
#[must_use]
pub fn club_answer(connection: u64, key: &str, args: &[String]) -> RawMessage {
    let args = if args.is_empty() {
        vec![libretrv_codec::Secret::new(String::new())]
    } else {
        args.iter()
            .cloned()
            .map(libretrv_codec::Secret::new)
            .collect()
    };
    let line = wire::ChatMessage {
        line_kind: Some(super::SYSTEM_LINE_KIND),
        text: libretrv_codec::Secret::new(key.to_owned()),
        channel: super::INFO_CHANNEL.to_owned(),
        unknown_11: Some(args),
        ..wire::ChatMessage::default()
    };
    net_nm(connection, line)
}

/// The answer of a `/renameworld` (`WORLD_RENAME`), on the world connection: `{0: 0, 1: the
/// name}` for a renamed world, which the client shows as `$SlashCommand_RenameWorld_SuccessFormat`
/// with the name, else `{0: 1, 2: a text key}`, which it shows as that text (FACT the handler
/// `FUN_140441550`: f0 0 the success line with f1, any other f0 the text of f2; ours the code 1).
#[must_use]
pub fn rename_world_result(renamed: Result<&str, &str>) -> RawMessage {
    use libretrv_codec::Message;
    let text = |text: &str| Some(libretrv_codec::Secret::new(text.to_owned()));
    match renamed {
        Ok(name) => wire::RenameWorldResult {
            unknown_0: Some(0),
            unknown_1: text(name),
            ..wire::RenameWorldResult::default()
        },
        Err(key) => wire::RenameWorldResult {
            unknown_0: Some(1),
            unknown_2: text(key),
            ..wire::RenameWorldResult::default()
        },
    }
    .to_raw()
}

/// A club request's answer as a world notice: `WORLD_LOC_NOTIFICATION {1: key, 3: -65536, 4:
/// args}`, f3 the system line's kind and f4 present when empty (OBSERVED,
/// `$SlashCommand_ZoneRestrict_RankPermissionsNeeded_*`).
#[must_use]
pub fn club_notice(key: &str, args: &[String]) -> RawMessage {
    use libretrv_codec::Message;
    wire::WorldLocNotification {
        key: key.to_owned(),
        unknown_3: Some(super::SYSTEM_LINE_KIND),
        unknown_4: Some(args.to_vec()),
        ..wire::WorldLocNotification::default()
    }
    .to_raw()
}

/// A fixture event's answer to `actor`, the entity the event came on, on the fixture service
/// component (field 4 419): `StartedPlacement (bool)`, `Remove (int code)`, `LevelUp (int code)`
/// or `PayUpkeep ()` (FACT the client's handlers' layouts; ours that each request is answered,
/// and with whom).
#[must_use]
pub fn fixture_answer(
    actor: u64,
    name: &str,
    params: &[crate::world::net_event::Param],
) -> RawMessage {
    let component = crate::world::net_event::FIXTURE_COMPONENT_ID;
    super::events::action_event(actor, name, params, component)
}

/// The name of `club`'s chat channel, `|club<club id>` (ours: the official suffix is UNKNOWN).
#[must_use]
pub fn club_channel_name(club: ClubId) -> String {
    format!("{CLUB_CHANNEL_PREFIX}{}", club.0)
}

/// The club whose chat channel `name` is ([`club_channel_name`]'s inverse).
#[must_use]
pub fn club_of_channel(name: &str) -> Option<ClubId> {
    let id = name.strip_prefix(CLUB_CHANNEL_PREFIX)?;
    id.parse().ok().filter(|&id: &i64| id > 0).map(ClubId)
}

/// The client of `connection` joined to `club`'s chat channel under the club's name `shown`:
/// `CHANNEL_JOIN {0: "|club<id>", 1: name}`, f1 carrying the display string as `$Channel_World`
/// does for a world's channel, which the client looks up as a club name.
#[must_use]
pub fn club_channel_joined(connection: u64, club: ClubId, shown: &str) -> RawMessage {
    let join = wire::ChannelJoin {
        channel_name: club_channel_name(club),
        channel_class: Some(shown.to_owned()),
        ..wire::ChannelJoin::default()
    };
    net_nm(connection, join)
}

/// The client of `connection` taken out of `club`'s chat channel: `NM_CHANNEL_LEFT {0:
/// "|club<id>"}`, as a world change leaves a world's channel (OBSERVED the form).
#[must_use]
pub fn club_channel_left(connection: u64, club: ClubId) -> RawMessage {
    let left = wire::NmChannelLeft {
        channel_name: club_channel_name(club),
        ..wire::NmChannelLeft::default()
    };
    net_nm(connection, left)
}

/// A timepoint `{0: Unix ms}` (OBSERVED, the clubless 0x188 f2 of the goldens).
fn timepoint(ms: i64) -> Val {
    Val::Obj(Obj::new().with(0, Val::I64(ms)))
}

/// 0x188's fields of `badge`: f0 and f1 for every view, f2 and f3 the owner's (module docs).
fn badge_fields(badge: &Badge) -> Vec<(u64, Val)> {
    let (id, name) = badge
        .primary
        .clone()
        .map_or((0, String::new()), |(id, name)| (id.0, name));
    // f0 the primary club's name, which the nameplate shows under the player's.
    let mut fields = vec![(0, Val::Str(name)), (1, Val::I64(id))];
    // f2 the last primary change, left out when there was none since trvd started.
    if let Some(at) = badge.changed_at {
        fields.push((2, timepoint(at.saturating_mul(1_000))));
    }
    let order = badge.order.iter().map(|club| Val::I64(club.0)).collect();
    fields.push((3, Val::List(order)));
    fields
}

/// The own entity's 0x188 at its entry; `None` for a player in no club and with no primary club
/// change, whose 0x188 stays at the client's defaults.
///
/// # Errors
///
/// [`BuildError`] when a field does not fit the client's class, a bug here.
pub fn badge_body(badge: &Badge) -> Result<Option<Body>, BuildError> {
    if *badge == Badge::default() {
        return Ok(None);
    }
    let mut body = Body::new(CLUB_COMPONENT)?;
    for (num, value) in badge_fields(badge) {
        body.set(num, value)?;
    }
    Ok(Some(body))
}

/// The 0x188 change to `badge`: every field for the own entity, f0 and f1 for the others' view of
/// it (f2 and f3 are owner only, FACT flags 0x102).
///
/// # Errors
///
/// [`BuildError`] when a field does not fit the client's class, a bug here.
pub fn badge_delta(badge: &Badge, own: bool) -> Result<Delta, BuildError> {
    let mut delta = Delta::new(CLUB_COMPONENT)?;
    for (num, value) in badge_fields(badge) {
        if own || num < 2 {
            delta.set(num, value)?;
        }
    }
    Ok(delta)
}

/// The world service entities of a club's world (module docs), by their names: the two chests'
/// ([`ChestKind::service`]), then these (OBSERVED: a club's world's entry, not a vault club's).
pub const CLUB_WORLD_SERVICES: [&str; 4] = [
    "clubvault",
    "clubfixtures",
    "fixtureservice",
    "adventureservice",
];

/// What section 1 field 0 of every club service's storage holds (OBSERVED: 591,498,632 in each of
/// the 15 club storages of the capture, and in the hub's `gmworldinventory`; its meaning UNKNOWN).
pub const STORAGE_TAG: i64 = 591_498_632;

/// The club chests' storage, the `clubchest` and `officerchest` services' (FACT, index 211).
pub const CLUB_CHEST: u64 = 0x1A6;

/// The Clubit vault's storage, the `clubvault` service's (FACT, the schema's ClubVault, index 407).
pub const CLUB_VAULT: u64 = 0x32E;

/// The fixtures the club holds, the `clubfixtures` service's (FACT, ClubFixtures, index 408).
pub const CLUB_FIXTURES: u64 = 0x330;

/// The fixtures' placements in the world, the `fixtureservice`'s (FACT, index 410).
pub const FIXTURE_PLACEMENTS: u64 = 0x334;

/// The adventures of the club's adventure board, the `adventureservice`'s (FACT, index 418), and
/// their state (FACT, index 416).
pub const ADVENTURES: u64 = 0x344;
const ADVENTURE_STATE: u64 = 0x340;

/// The empty component each club service ends with but the fixture service (OBSERVED, index 422):
/// one section of no field, its END alone (OBSERVED 15 of 15; the schema names no section).
const SERVICE_TAIL: u64 = 0x34C;

/// [`SERVICE_TAIL`]'s body.
fn service_tail() -> Vec<u8> {
    let end = u8::try_from(libretrv_content::binfab::END).expect("END is one byte");
    vec![end]
}

/// The Clubit vault's slots (OBSERVED 40 in a new club's world and a mature one's).
const VAULT_SLOTS: usize = 40;

/// The fixtures' slots (OBSERVED 100).
const FIXTURE_SLOTS: usize = 100;

/// The fixture placements' group sizes by `KFixtureType` (OBSERVED: 2, 4, 3, 2 and 1).
const FIXTURE_GROUPS: [usize; 5] = [2, 4, 3, 2, 1];

/// The fixture component (FACT, index 409): s0 f2 the tier, f3 the paid-until timepoint.
const FIXTURE: u64 = 0x332;

/// The adventure board's rows, one per Hero Rally Point, each at its class's defaults without a
/// hero (OBSERVED: 5 in a new club's world, the mature club's five heroes there).
pub const ADVENTURE_ROWS: usize = libretrv_world::club_heroes::MAX_POINTS;

/// The adventure row's class (FACT, the schema's unnamed `class_1405f3ca0`).
const ADVENTURE_ROW_CLASS: &str = "class_1405f3ca0";

/// The class of `Club` f20's heroes (FACT, the exe's `NpcInfo`).
const NPC_INFO_CLASS: &str = "NpcInfo";

/// A club service's storage of component `wire`, a ServiceInventory's layout: `held`'s slots
/// (s0 f0), [`STORAGE_TAG`] (s1 f0) and `tail`, its section 2 (OBSERVED each).
///
/// # Errors
///
/// [`BuildError`] when the body does not fit the client's class, a bug here.
pub fn club_storage_body(
    wire: u64,
    held: &libretrv_world::inventory::Container,
    tail: &[(u64, Val)],
    items: &libretrv_content::tables::ItemCatalog,
) -> Result<Body, BuildError> {
    let mut body = Body::new(wire)?;
    body.set_in(0, 0, super::slot_list(held, items)?)?;
    body.set_in(1, 0, Val::Int(STORAGE_TAG))?;
    for (num, value) in tail {
        body.set_in(2, *num, value.clone())?;
    }
    Ok(body)
}

/// The club chest `held`'s 0x1A6: its slots (s0 f0), [`STORAGE_TAG`], s2 f0 true for the officer
/// chest (FACT: the window asks OfficerChest for the flag, `FUN_14073bcf0`) and s2 f1 its slot
/// count (OBSERVED: 40 and 55).
///
/// # Errors
///
/// [`BuildError`] when the body does not fit the client's class, a bug here.
pub fn club_chest_body(
    held: &libretrv_world::inventory::Container,
    officer: bool,
    items: &libretrv_content::tables::ItemCatalog,
) -> Result<Body, BuildError> {
    let slots = i64::try_from(held.len()).unwrap_or(i64::MAX);
    let tail = [(0, Val::Bool(officer)), (1, Val::Int(slots))];
    club_storage_body(CLUB_CHEST, held, &tail, items)
}

/// The world service `id` of a club's world named `name`, as the hub's services are: an entity of
/// kind 0x36 holding `base`, the `gmworldinventory` service's 0x0, then `components`.
fn club_service(
    id: u64,
    name: &str,
    base: &[u8],
    components: Vec<(u64, Vec<u8>)>,
) -> crate::world::content::ServiceEntity {
    let mut entity = libretrv_entity::EntityBuilder::new(SERVICE_KIND, id.cast_signed());
    entity.push_raw(0x0, base.to_vec());
    for (wire, body) in components {
        entity.push_raw(wire, body);
    }
    crate::world::content::ServiceEntity {
        id,
        name: Some(name.to_owned()),
        entity: entity.assemble().into(),
    }
}

/// The entity kind byte of a world service (OBSERVED: 27 of the hub's 28).
const SERVICE_KIND: u8 = 0x36;

/// The world services of a club's world (module docs).
pub struct ClubWorldServices<'a> {
    /// The `clubchest` and `officerchest` entities.
    pub chests: [(ChestKind, u64); 2],
    /// The chests' size, the club type's ([`ClubData::chest_size`]).
    pub chest_size: usize,
    /// The other services' entities, in [`CLUB_WORLD_SERVICES`]' order, and the entities of the
    /// starting fixtures (`libretrv_world::club_fixtures::FixtureData::starting`): a club's
    /// world's; `None` for a vault club's.
    pub others: Option<([u64; 4], [u64; 2])>,
    /// The `gmworldinventory` service's 0x0, which every club service holds.
    pub base: &'a [u8],
}

impl ClubWorldServices<'_> {
    /// The services as the world's entry adds them to the hub's: the chests empty (each player's
    /// entry fills them, [`club_entry_bodies`]), then a new club's vault, fixtures, placements
    /// at `now_ms` and adventure board (OBSERVED, module docs).
    ///
    /// # Errors
    ///
    /// [`BuildError`] when a body does not fit the client's class, a bug here.
    pub fn build(
        &self,
        now_ms: i64,
        items: &libretrv_content::tables::ItemCatalog,
    ) -> Result<Vec<crate::world::content::ServiceEntity>, BuildError> {
        use libretrv_world::inventory::{Container, ContainerKind};
        let empty = Container::new(ContainerKind::ClubService, self.chest_size);
        let tail = service_tail();
        let mut services = Vec::new();
        for (kind, id) in self.chests {
            let body = club_chest_body(&empty, kind == ChestKind::Officer, items)?;
            let components = vec![(CLUB_CHEST, body.encode()), (SERVICE_TAIL, tail.clone())];
            let name = kind.service().unwrap_or_default();
            services.push(club_service(id, name, self.base, components));
        }
        let Some(([vault, fixtures, placements, adventures], held)) = self.others else {
            return Ok(services);
        };
        let [vault_name, fixtures_name, placements_name, adventures_name] = CLUB_WORLD_SERVICES;
        // A new club's, which each player's entry shows as its club holds them
        // ([`club_entry_bodies`]).
        let new = Fixtures::from_rows(libretrv_store::ClubFixtureRows::default());
        let mut held = held.into_iter();
        let mut next_id = || held.next().unwrap_or_default();
        let vault_body = club_vault_body(&new, &mut next_id, items)?.encode();
        let components = vec![(CLUB_VAULT, vault_body), (SERVICE_TAIL, tail.clone())];
        services.push(club_service(vault, vault_name, self.base, components));
        let fixtures_body = club_fixtures_body(&new, now_ms, &mut next_id)?.encode();
        let components = vec![(CLUB_FIXTURES, fixtures_body), (SERVICE_TAIL, tail)];
        services.push(club_service(fixtures, fixtures_name, self.base, components));
        let placements_body = fixture_placements_body(&new, 0, now_ms)?;
        let components = vec![(FIXTURE_PLACEMENTS, placements_body)];
        services.push(club_service(
            placements,
            placements_name,
            self.base,
            components,
        ));
        let components = adventure_bodies()?;
        services.push(club_service(
            adventures,
            adventures_name,
            self.base,
            components,
        ));
        Ok(services)
    }
}

/// The Clubit vault of `fixtures`: its Clubits in slot 0, its slots and cap in s2 (OBSERVED: a new
/// club's 40 empty slots and 3,000; a mature club's 40,221 Clubits in slot 0 and −1).
fn club_vault_body(
    fixtures: &Fixtures,
    next_id: &mut dyn FnMut() -> u64,
    items: &libretrv_content::tables::ItemCatalog,
) -> Result<Body, BuildError> {
    use libretrv_world::inventory::{Container, ContainerKind, Item, Slot};
    let mut vault = Container::new(ContainerKind::ClubService, VAULT_SLOTS);
    if let Ok(count) = u32::try_from(fixtures.clubits)
        && count > 0
    {
        let item = Item {
            id: libretrv_world::EntityId(next_id()),
            prefab: libretrv_world::club_fixtures::CLUBIT.to_owned(),
            data: libretrv_world::inventory::ItemData::default(),
            locked: None,
            decay: Vec::new(),
        };
        vault.put(0, Some(Slot { item, count }));
    }
    let slots = i64::try_from(VAULT_SLOTS).unwrap_or(i64::MAX);
    let tail = [
        (0, Val::Int(slots)),
        (1, Val::Int(fixtures.cap().unwrap_or(-1))),
    ];
    club_storage_body(CLUB_VAULT, &vault, &tail, items)
}

/// The fixtures `fixtures` owns at `now`, each in its slot over its prefab with its 0x332 tier
/// (f2) and paid-until time (f3), and the slot count in s2 f0 (OBSERVED, the tier and time on
/// every fixture of a mature club's; ours the prefab form, the official sends each whole).
fn club_fixtures_body(
    fixtures: &Fixtures,
    now: i64,
    next_id: &mut dyn FnMut() -> u64,
) -> Result<Body, BuildError> {
    let mut slots = vec![super::inventory::empty_slot(); FIXTURE_SLOTS];
    for (slot, owned) in &fixtures.owned {
        let Some(at) = usize::try_from(*slot).ok().filter(|&at| at < FIXTURE_SLOTS) else {
            continue;
        };
        let mut state = Delta::new(FIXTURE)?;
        state.set(2, Val::Int(owned.tier.into()))?;
        state.set(3, timepoint(fixtures.shown_until(owned, now)))?;
        let id = i64::try_from(next_id()).unwrap_or(i64::MAX);
        let item = Val::prefab_with(&owned.prefab, id, vec![(FIXTURE, state.encode())]);
        slots[at] = Val::Obj(Obj::new().with(0, item).with(1, Val::Int(1)));
    }
    let mut body = Body::new(CLUB_FIXTURES)?;
    body.set_in(0, 0, Val::List(slots))?;
    body.set_in(1, 0, Val::Int(STORAGE_TAG))?;
    let count = i64::try_from(FIXTURE_SLOTS).unwrap_or(i64::MAX);
    body.set_in(2, 0, Val::Int(count))?;
    Ok(body)
}

/// The fixture places of `fixtures` at `level` and `now` (Unix ms): per `KFixtureType` its group's
/// places, each `{0: the fixture's slot (−1 none), 1: its blueprint's origin (i32::MAX thrice
/// none), 2: its quarter turns, 3: the placed tier's blueprint ("" none), 4: locked at the level,
/// 5: its placer (0 none)}`, f2 empty, f3 and f4 the period's start and end (OBSERVED a new
/// club's and a mature club's; INFERRED the turns and the lock; module docs of
/// `libretrv_world::club_fixtures`).
///
/// # Errors
///
/// [`BuildError`] when the body does not fit the client's class, a bug here.
pub fn fixture_placements_body(
    fixtures: &Fixtures,
    level: u32,
    now: i64,
) -> Result<Vec<u8>, BuildError> {
    use libretrv_world::club_fixtures::{self, period_end, period_start};
    let table = club_fixtures::data();
    let nowhere = i64::from(i32::MAX);
    let place = |kind: u8, index: u8| {
        let locked = !table.open(kind, index, level);
        let placed = fixtures.at_place(kind, index).and_then(|(slot, owned)| {
            let place = owned.place?;
            let blueprint = table.get(&owned.prefab)?.blueprint_file(owned.tier);
            Some((slot, place, blueprint))
        });
        let obj = match placed {
            Some((slot, place, blueprint)) => Obj::new()
                .with(0, Val::Int(slot.into()))
                .with(1, Val::Ints(place.at.map(i64::from).to_vec()))
                .with(2, Val::Int(place.turns.into()))
                .with(3, Val::Str(blueprint))
                .with(4, Val::Int(i64::from(locked)))
                .with(5, Val::I64(place.by.0)),
            None => Obj::new()
                .with(0, Val::Int(-1))
                .with(1, Val::Ints(vec![nowhere; 3]))
                .with(2, Val::Int(0))
                .with(3, Val::Str(String::new()))
                .with(4, Val::Int(i64::from(locked)))
                .with(5, Val::I64(0)),
        };
        Val::Obj(obj)
    };
    let groups = (0u8..).zip(FIXTURE_GROUPS).map(|(kind, size)| {
        let places = (0u8..).take(size).map(|index| place(kind, index)).collect();
        Val::Obj(Obj::new().with(0, Val::List(places)))
    });
    let mut body = Body::new(FIXTURE_PLACEMENTS)?;
    body.set(0, Val::List(groups.collect()))?
        .set(2, Val::List(Vec::new()))?
        .set(3, timepoint(period_start(now)))?
        .set(4, timepoint(period_end(now)))?;
    Ok(body.encode())
}

/// The fixture services of a club's world: `clubvault`, `clubfixtures` and `fixtureservice`'s
/// entity ids, and what they show: the club's fixtures at its level.
pub struct FixtureServices<'a> {
    /// The three services' entities, in that order.
    pub ids: [u64; 3],
    /// The club's fixtures.
    pub fixtures: &'a Fixtures,
    /// The club's level.
    pub level: u32,
}

impl FixtureServices<'_> {
    /// Each service's entity, component and body at `now`, `next_id` giving the items' ids.
    ///
    /// # Errors
    ///
    /// [`BuildError`] when a body does not fit the client's class, a bug here.
    pub fn bodies(
        &self,
        now: i64,
        next_id: &mut dyn FnMut() -> u64,
        items: &libretrv_content::tables::ItemCatalog,
    ) -> Result<Vec<(u64, u64, Vec<u8>)>, BuildError> {
        let [vault, held, places] = self.ids;
        Ok(vec![
            (
                vault,
                CLUB_VAULT,
                club_vault_body(self.fixtures, next_id, items)?.encode(),
            ),
            (
                held,
                CLUB_FIXTURES,
                club_fixtures_body(self.fixtures, now, next_id)?.encode(),
            ),
            (
                places,
                FIXTURE_PLACEMENTS,
                fixture_placements_body(self.fixtures, self.level, now)?,
            ),
        ])
    }

    /// The services' updates at `now`, each body whole (`WORLD_ENTITY_UPDATE`, ours: the
    /// official deltas are UNKNOWN).
    ///
    /// # Errors
    ///
    /// [`BuildError`] when a body does not fit the client's class, a bug here.
    pub fn updates(
        &self,
        now: i64,
        next_id: &mut dyn FnMut() -> u64,
        items: &libretrv_content::tables::ItemCatalog,
    ) -> Result<Vec<RawMessage>, BuildError> {
        let bodies = self.bodies(now, next_id, items)?;
        let update = |(service, wire, body): (u64, u64, Vec<u8>)| {
            let mut run = UpdateBuilder::new();
            run.push_raw(wire, body);
            entity_update(service, &[run.bytes()])
        };
        Ok(bodies.into_iter().map(update).collect())
    }
}

/// A new club's adventure board: [`ADVENTURE_ROWS`] rows at their defaults, written whole, no
/// ids and no names, and an empty state (OBSERVED, module docs).
fn adventure_bodies() -> Result<Vec<(u64, Vec<u8>)>, BuildError> {
    let board = adventure_board_body(&Default::default())?;
    // The map form of the empty bigmap, which the client reads as the official's (FACT, both
    // forms, `FUN_14091c730`, `FUN_14091c600`).
    let mut state = Body::new(ADVENTURE_STATE)?;
    state.set(0, Val::Map(Vec::new()))?;
    Ok(vec![(ADVENTURES, board), (ADVENTURE_STATE, state.encode())])
}

/// One row of the adventure board: `hero`'s, or with `None` the class's defaults written whole
/// (module docs).
fn adventure_row(hero: Option<&BoardRow>) -> Result<Val, BuildError> {
    let mut row = ObjectBuilder::new(ADVENTURE_ROW_CLASS)?;
    let Some(hero) = hero else {
        row.set(0, Val::I64(0))?
            .set(1, Val::Str(String::new()))?
            .set(2, timepoint(0))?
            .set(3, timepoint(0))?
            .set(4, Val::F32(f32::MAX))?
            .set(5, Val::F32(0.0))?
            .set(6, Val::F32(0.0))?
            .set(7, Val::Bool(true))?
            .set(8, Val::Floats(vec![0.0; 3]))?
            .set(9, Val::F32(0.0))?
            .set(10, Val::I64(0))?;
        return Ok(row.into_val());
    };
    let summoner = hero.summoner.map_or(0, |account| account.0);
    row.set(0, Val::I64(hero.entity.0.cast_signed()))?
        .set(1, Val::Str(hero.prefab.clone()))?
        .set(2, timepoint(hero.rolled_ms))?
        .set(3, timepoint(hero.summoned_ms))?
        .set(4, Val::F32(0.0))?
        .set(5, Val::F32(0.0))?
        .set(6, Val::F32(hero.stay_s as f32))?
        .set(7, Val::Bool(true))?
        .set(8, Val::Floats(hero.position.to_vec()))?
        .set(9, Val::F32(hero.yaw))?
        .set(10, Val::I64(summoner))?;
    Ok(row.into_val())
}

/// The club's adventure board 0x344 with `heroes` at their points, f1 and f2 empty (module docs).
///
/// # Errors
///
/// [`BuildError`] when the body does not fit the client's class, a bug here.
pub fn adventure_board_body(
    heroes: &[Option<BoardRow>; ADVENTURE_ROWS],
) -> Result<Vec<u8>, BuildError> {
    let rows = heroes.iter().map(|hero| adventure_row(hero.as_ref()));
    let mut board = Body::new(ADVENTURES)?;
    board
        .set(0, Val::List(rows.collect::<Result<_, _>>()?))?
        .set(1, Val::List(Vec::new()))?
        .set(2, Val::List(Vec::new()))?;
    Ok(board.encode())
}

/// The adventure board's row of point `slot` changed to `hero`, on the club's world's
/// `adventureservice` `service` (module docs).
///
/// # Errors
///
/// [`BuildError`] when the row does not fit the client's class, a bug here.
pub fn adventure_row_delta(
    service: u64,
    slot: u8,
    hero: Option<&BoardRow>,
) -> Result<RawMessage, BuildError> {
    let rows = ADVENTURE_ROWS as u64;
    let mut delta = Delta::new(ADVENTURES)?;
    delta.set_index(0, rows, u64::from(slot), adventure_row(hero)?)?;
    let mut update = UpdateBuilder::new();
    update.push_delta(&delta);
    Ok(entity_update(service, &[update.bytes()]))
}

/// What a player's entry of a club's world shows in place of the services' own: each chest
/// service of `chests` with its club's slots ([`club_chest_body`]), and with `fixtures` the
/// club's vault, fixtures and fixture places at `now_ms` ([`FixtureServices::bodies`], `next_id`
/// giving the items' ids). Each is a service's entity id, its component and the component's
/// body.
///
/// # Errors
///
/// [`BuildError`] when a body does not fit the client's class, a bug here.
pub fn club_entry_bodies(
    chests: &[(ChestKind, u64, libretrv_world::inventory::Container)],
    fixtures: Option<&FixtureServices<'_>>,
    now_ms: i64,
    next_id: &mut dyn FnMut() -> u64,
    items: &libretrv_content::tables::ItemCatalog,
) -> Result<Vec<(u64, u64, Vec<u8>)>, BuildError> {
    let mut bodies = Vec::new();
    for (kind, service, held) in chests {
        let body = club_chest_body(held, *kind == ChestKind::Officer, items)?;
        bodies.push((*service, CLUB_CHEST, body.encode()));
    }
    if let Some(fixtures) = fixtures {
        bodies.extend(fixtures.bodies(now_ms, next_id, items)?);
    }
    Ok(bodies)
}

/// The hub's services the entry of a club's world of `kind` leaves out, besides those an
/// adventure world's does (`crate::world::content::HUB_ONLY_SERVICES`): a vault club's world its
/// community chest service, a club's world its fishing service (OBSERVED: one vault club's and two
/// club's worlds' entries); none for any other world.
#[must_use]
pub fn hub_services_left_out(kind: libretrv_store::WorldKind) -> &'static [&'static str] {
    match kind {
        libretrv_store::WorldKind::VaultClub => &["gmworldinventory"],
        libretrv_store::WorldKind::Club => &["FishingService"],
        _ => &[],
    }
}

/// The world permissions component a world's `worldpermissions` service holds (FACT, index 114).
pub const WORLD_PERMISSIONS: u64 = 0xE4;

/// `ZonePermissionRecord` f0 ByRank (FACT `KClubZoneRestrictionType` 1, the record's default).
const BY_RANK: i64 = 1;

/// `ZonePermissionRecord` f0 ByAccount (FACT `KClubZoneRestrictionType` 0, `FUN_1405a1d30`).
const BY_ACCOUNT: i64 = 0;

/// `ZoneAccountPermissionRecord` f1 of a builder: bit 0, may build there (FACT `FUN_1407ce160`).
const BUILDER: i64 = 1;

/// A club's world's 0xE4 with the zone records `zones` (module docs).
#[must_use]
pub fn world_permissions_body(zones: &[(u32, Zone)]) -> Vec<u8> {
    let builder = builder_entry;
    let record = |zone: &Zone| {
        // f1 is an `int`: the mask's 32 bits as the client keeps them (NOBODY's bit 31 its sign).
        let mask = i64::from(zone.mask.cast_signed());
        let kind = if zone.by_account { BY_ACCOUNT } else { BY_RANK };
        Obj::new()
            .with(0, Val::Int(kind))
            .with(1, Val::Int(mask))
            .with(2, Val::Map(zone.builders.iter().map(builder).collect()))
            .with(3, Val::Bool(zone.damageable))
    };
    let records = zones
        .iter()
        .map(|(key, zone)| (u64::from(*key), Val::Obj(record(zone))));
    let mut body = Body::new(WORLD_PERMISSIONS).expect("0xE4 is in the component schema");
    let fields = [
        (0, Val::Map(Vec::new())),
        (3, Val::List(Vec::new())),
        (4, Val::Map(records.collect())),
    ];
    for (num, value) in fields {
        body.set(num, value).expect("the fields fit 0xE4");
    }
    body.encode()
}

/// The `worldpermissions` service entity `service`'s update of one zone record, `key` now `zone`,
/// its world holding `count` records: `WORLD_ENTITY_UPDATE` with the 0xE4 delta of f4, op 1 (a
/// fresh record at the client's defaults, f0 1, f1 0, no builder, f3 true, then the fields read
/// into it), so only the fields off those defaults go (OBSERVED 2, `RestrictZone`: `{1: mask}`
/// and the map's count after it).
#[must_use]
pub fn world_permissions_delta(service: u64, key: u32, zone: &Zone, count: usize) -> RawMessage {
    let mut record = Obj::new();
    if zone.by_account {
        record = record.with(0, Val::Int(BY_ACCOUNT));
    }
    if zone.mask != 0 {
        record = record.with(1, Val::Int(i64::from(zone.mask.cast_signed())));
    }
    if !zone.builders.is_empty() {
        let builders = zone.builders.iter().map(builder_entry).collect();
        record = record.with(2, Val::Map(builders));
    }
    if !zone.damageable {
        record = record.with(3, Val::Bool(false));
    }
    let mut delta = Delta::new(WORLD_PERMISSIONS).expect("0xE4 is in the component schema");
    delta
        .insert_entry(4, u64::from(key), Val::Obj(record))
        .and_then(|delta| delta.map_count(4, count as u64))
        .expect("the record fits 0xE4 f4");
    let mut update = UpdateBuilder::new();
    update.push_delta(&delta);
    entity_update(service, &[update.bytes()])
}

/// A zone's builder's entry of the record's f2: `{0: account, 1: 1}`, keyed by the account.
fn builder_entry(account: &AccountId) -> (u64, Val) {
    let record = Obj::new()
        .with(0, Val::I64(account.0))
        .with(1, Val::Int(BUILDER));
    (account.0.cast_unsigned(), Val::Obj(record))
}

#[cfg(test)]
mod tests {
    use libretrv_entity::ObjectView;
    use libretrv_world::clubs::{Member, Permission, RankSetting};
    use libretrv_world::data::Data;

    use super::*;

    #[test]
    fn a_club_state_reads_back_with_nine_ranks() {
        let data = Data::builtin().clubs();
        let (master, invited) = (AccountId(7), AccountId(12));
        let member = |rank, name: &str| Member {
            name: Some(name.to_owned()),
            rank,
            joined_at: 1_000,
            join_chat: true,
            position: 0,
            primary: true,
            power_rank: 0,
            last_online: None,
        };
        let mut ranks: [RankSetting; 9] = Default::default();
        ranks[4].name = Some("Zq Mates".to_owned());
        let club = Club {
            id: ClubId(3),
            name: "Zq Crew".to_owned(),
            kind: ClubType::Storage,
            motd: "zq".to_owned(),
            world: libretrv_store::WorldId(5),
            members: [
                (master, member(Rank::MASTER, "Zqmaster")),
                (invited, member(Rank::INVITED, "Zqinvited")),
            ]
            .into(),
            ranks,
            blocked: [AccountId(40)].into(),
            zones: Default::default(),
            fixture_auto_pay: false,
            progress: Default::default(),
            log: Default::default(),
            recent: Default::default(),
            fixtures: Default::default(),
            heroes: Default::default(),
            hq_opt_out: false,
            world_name: None,
            world_text_id: Some("zqcrew".to_owned()),
        };
        let bytes = club_object(&club, data, |account| account == master, -1_000_005);
        let view = ObjectView::parse(CLUB_CLASS, &bytes).unwrap();
        // Every part as the client's readers take it: f11's permission arrays are uint arrays,
        // which the client reads only on wire 1 (FACT, `RankPermissions`' constructor). On wire 0
        // it read every rank as holding nothing, and refused every build by rank (the rig).
        assert_eq!(view.notes(), []);
        assert_eq!(view.get(0, 0), Some(Val::I64(3)));
        assert_eq!(view.get(0, 3), Some(Val::List(vec![Val::I64(-1_000_005)])));
        let text_id = Val::Str("zqcrew".to_owned());
        assert_eq!(view.get(0, 8), Some(Val::List(vec![text_id])));
        assert_eq!(view.get(0, 13), Some(Val::Int(VAULT_CLUB)));
        assert_eq!(view.get(0, 19), Some(Val::List(vec![Val::I64(40)])));
        // f4 keyed by the account, each member's f2 the same id; the online bit.
        let Some(Val::Map(members)) = view.get(0, 4) else {
            panic!("the members");
        };
        let keys: Vec<u64> = members.iter().map(|(key, _)| *key).collect();
        assert_eq!(keys, [7, 12]);
        let Val::Obj(first) = &members[0].1 else {
            panic!("a member object");
        };
        assert_eq!(first.get(0, 1), Some(&Val::Int(8)));
        assert_eq!(first.get(0, 2), Some(&Val::I64(7)));
        assert_eq!(first.get(0, 4), Some(&Val::Int(ONLINE)));
        // f11: ranks 0 to 8 in the official lists' order (OBSERVED), the Master's every named
        // permission and the deprecated 1, a non-member's none.
        let Some(Val::List(ranks)) = view.get(0, 11) else {
            panic!("the ranks");
        };
        assert_eq!(ranks.len(), 9);
        let ids = |rank: usize| match &ranks[rank] {
            Val::Obj(obj) => match obj.get(0, 0) {
                Some(Val::List(ids)) => ids.clone(),
                _ => Vec::new(),
            },
            _ => panic!("a rank object"),
        };
        assert_eq!((ids(0).len(), ids(8).len()), (0, Permission::ALL.len() + 1));
        let member = [1, 25, 2, 5, 10, 13, 26, 27, 17].map(Val::Int);
        assert_eq!(ids(3), member);
        let Val::Obj(master_rank) = &ranks[8] else {
            panic!("a rank object");
        };
        let basic = Val::Int(Permission::ZoneRestrictLow.id().into());
        assert!(matches!(master_rank.get(0, 0), Some(Val::List(ids)) if ids.contains(&basic)));
        let Some(Val::Map(names)) = view.get(0, 10) else {
            panic!("the rank names");
        };
        assert_eq!(names.len(), 1);
        assert_eq!(names[0].0, 4);
    }
}
