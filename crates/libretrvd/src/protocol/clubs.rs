//! Clubs on the wire. The client learns everything about a
//! club from one message, `CLUB_STATE` (0x0FCCE279): the whole [`CLUB_CLASS`] object, or that the
//! local player is out of it. It builds the club window, the roster, the invite prompt and its
//! `$ClubLog_*` lines from its cache itself (FACT `FUN_1402357c0`). A player's own 0x188 holds its
//! primary club and its club order; the others' view of it the primary club alone.
//!
//! | What | Form | Basis |
//! |---|---|---|
//! | [`club_state`] | `NET_NM {0: session, 1: CLUB_STATE {0: id, 1: Club, 2: false}}` on the AS | FACT the fields and their reading; INFERRED the carrier (the handler is registered with `NM_ACCOUNT_ID`'s); ours when |
//! | the `Club` object | f0 id, f1 name, f2 MOTD, f3 `[the club's world]`, f4 the members keyed by the social id of 0x00 s1 f3 (`{0: name, 1: rank, 2: social id, 4: 1 when online, 8: join chat}`), f10 custom rank names, f11 the permissions of ranks 0 to 8, always nine, f13 1 for a vault club; every other field left out, its default (the reader resets the object first, FACT `FUN_140591870`) | FACT fields; ours the whole object every time, f13, member f2 and f4, and the key |
//! | [`club_removed`] | `CLUB_STATE {0: id, 2: true}` | FACT |
//! | [`badge_body`], [`badge_delta`] | 0x188 f0 the primary club's name, f1 its id, f2 a timepoint of the last primary change (ms), f3 the club ids in order | FACT f0, f3; OBSERVED f0 with f1; ours f2 and f0's value |
//! | [`club_line`] | a `#INFO` system line on the AS | ours |
//! | [`world_permissions_body`], [`world_permissions_update`] | a club's world's `worldpermissions` service 0xE4: f4 `{zone key: ZonePermissionRecord {0: 1 ByRank or 0 ByAccount, 1: the mask, 2: {account: {0: account, 1: 1}} its builders, 3: damageable}}`, f0 and f1 always written (a record without f1 reads as mask 0, nobody); f0 and f3 empty, as every golden's | FACT the schema and the policy's reading (`FUN_1407ce160`, `FUN_1407ce680`, `FUN_1407ce7f0`; the builder record `FUN_14053ace0`); ours f1 the mask as `RestrictZone` sends it, and the builder record's f0 |
//! | [`club_chest_service`], [`club_chest_inventory`] | a club's world's `clubchest` and `officerchest` services: entity kind 0x36 holding the `gmworldinventory` service's 0x0 and a 0x1A6 (the ServiceInventory, s0 f0 the slots, s2 f0 true for the officer chest); its whole 0x1A6 to a player at its chest's use | FACT the names, the component and the officer flag the window reads (`FUN_14073bdd0`, `FUN_14073bcf0`); ours the rest |
//! | [`club_channel_joined`], [`club_channel_left`] | `CHANNEL_JOIN {0: "\|club<id>", 1: the club's name}`, `NM_CHANNEL_LEFT {0: "\|club<id>"}` in `NET_NM` on the AS | FACT the `\|club` prefix makes a class-3 channel, tied to its club by its display string as a club name (`FUN_1403011c0`, `FUN_140233970`); ours the id after the prefix and f1 the name |

use libretrv_codec::RawMessage;
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_entity::{Body, BuildError, Delta, Obj, ObjectBuilder, UpdateBuilder, Val};
use libretrv_store::AccountId;
use libretrv_world::chests::ChestKind;
use libretrv_world::clubs::{Badge, Club, ClubData, ClubId, ClubType, Rank, Zone};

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
            // f2 the account, f4's online bit; f5, the last time online, left out.
            .set(2, Val::I64(account.0))
            .expect(IN_SCHEMA)
            .set(4, Val::Int(if online(account) { ONLINE } else { 0 }))
            .expect(IN_SCHEMA)
            .set(8, Val::Bool(member.join_chat))
            .expect(IN_SCHEMA);
        (key, entry.into_val())
    });
    let names = (0..RANKS).filter_map(|rank| {
        let name = club.ranks[usize::from(rank)].name.clone()?;
        let mut entry = ObjectBuilder::new(RANK_NAME_CLASS).expect(IN_SCHEMA);
        entry.set(0, Val::Str(name)).expect(IN_SCHEMA);
        Some((u64::from(rank), entry.into_val()))
    });
    let ranks = (0..RANKS).map(|rank| {
        let held = Rank::new(rank).map(|rank| club.permissions(data, rank));
        let ids = held.into_iter().flat_map(|held| held.iter());
        let ids = ids.map(|p| Val::Int(p.id().into())).collect();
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
        .set(10, Val::Map(names.collect()))
        .expect(IN_SCHEMA)
        .set(11, Val::List(ranks.collect()))
        .expect(IN_SCHEMA);
    // f13 left at its default (-1) for a club with a world.
    if club.kind == ClubType::Storage {
        object.set(13, Val::Int(VAULT_CLUB)).expect(IN_SCHEMA);
    }
    object.encode()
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

/// The club chest `held`'s 0x1A6: its slots as a ServiceInventory's (s0 f0), and s2 f0 true for
/// the officer chest (FACT: the window asks OfficerChest for the flag, `FUN_14073bcf0`).
///
/// # Errors
///
/// [`BuildError`] when the body does not fit the client's class, a bug here.
pub fn club_chest_body(
    held: &libretrv_world::inventory::Container,
    officer: bool,
    items: &libretrv_content::tables::ItemCatalog,
) -> Result<Body, BuildError> {
    let mut body = super::container_body(held, items)?;
    body.set_in(2, 0, Val::Bool(officer))?;
    Ok(body)
}

/// The club chest service `id` of `kind` (its name `kind`'s, `clubchest` or `officerchest`) of a
/// club's world's entry, `held` its slots, as the hub's services are: an entity of kind 0x36
/// holding `base`, the `gmworldinventory` service's 0x0, and its 0x1A6 (module docs).
///
/// # Errors
///
/// [`BuildError`] when the body does not fit the client's class, a bug here.
pub fn club_chest_service(
    id: u64,
    kind: ChestKind,
    base: &[u8],
    held: &libretrv_world::inventory::Container,
    items: &libretrv_content::tables::ItemCatalog,
) -> Result<crate::world::content::ServiceEntity, BuildError> {
    let mut entity = libretrv_entity::EntityBuilder::new(SERVICE_KIND, id.cast_signed());
    entity.push_raw(0x0, base.to_vec());
    entity.push(&club_chest_body(held, kind == ChestKind::Officer, items)?);
    Ok(crate::world::content::ServiceEntity {
        id,
        name: kind.service().map(str::to_owned),
        entity: entity.assemble().into(),
    })
}

/// The entity kind byte of a world service (OBSERVED: 27 of the hub's 28).
const SERVICE_KIND: u8 = 0x36;

/// The club chest service `service`'s whole 0x1A6 holding `held` ([`club_chest_body`]), what the
/// client's chest window shows when its chest is used.
///
/// # Errors
///
/// [`BuildError`] when the body does not fit the client's class, a bug here.
pub fn club_chest_inventory(
    service: u64,
    held: &libretrv_world::inventory::Container,
    officer: bool,
    items: &libretrv_content::tables::ItemCatalog,
) -> Result<RawMessage, BuildError> {
    let mut update = UpdateBuilder::new();
    update.push(&club_chest_body(held, officer, items)?);
    Ok(entity_update(service, &[update.bytes()]))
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
    let builder = |account: &AccountId| {
        let record = Obj::new()
            .with(0, Val::I64(account.0))
            .with(1, Val::Int(BUILDER));
        (account.0.cast_unsigned(), Val::Obj(record))
    };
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

/// The `worldpermissions` service entity `service`'s update to `zones`: `WORLD_ENTITY_UPDATE`
/// with the whole 0xE4, as the hourly challenge's service's.
#[must_use]
pub fn world_permissions_update(service: u64, zones: &[(u32, Zone)]) -> RawMessage {
    let mut update = UpdateBuilder::new();
    update.push_raw(WORLD_PERMISSIONS, world_permissions_body(zones));
    entity_update(service, &[update.bytes()])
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
            blocked: Default::default(),
            zones: Default::default(),
        };
        let bytes = club_object(&club, data, |account| account == master, -1_000_005);
        let view = ObjectView::parse(CLUB_CLASS, &bytes).unwrap();
        // Every part as the client's readers take it: f11's permission arrays are uint arrays,
        // which the client reads only on wire 1 (FACT, `RankPermissions`' constructor). On wire 0
        // it read every rank as holding nothing, and refused every build by rank (the rig).
        assert_eq!(view.notes(), []);
        assert_eq!(view.get(0, 0), Some(Val::I64(3)));
        assert_eq!(view.get(0, 3), Some(Val::List(vec![Val::I64(-1_000_005)])));
        assert_eq!(view.get(0, 13), Some(Val::Int(VAULT_CLUB)));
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
        // f11: ranks 0 to 8, the Master's every named permission, a non-member's none.
        let Some(Val::List(ranks)) = view.get(0, 11) else {
            panic!("the ranks");
        };
        assert_eq!(ranks.len(), 9);
        let ids = |rank: usize| match &ranks[rank] {
            Val::Obj(obj) => match obj.get(0, 0) {
                Some(Val::List(ids)) => ids.len(),
                _ => 0,
            },
            _ => panic!("a rank object"),
        };
        assert_eq!((ids(0), ids(8)), (0, Permission::ALL.len()));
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
