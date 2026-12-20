//! The lines sent to every player of the server on the wire (`crate::broadcasts`), each in
//! `NET_NM` on the AS, whose dispatcher of `CHAT_MESSAGE` registers their handlers
//! (`DAT_1413c0b58`).

use libretrv_codec::RawMessage;
use libretrv_codec::Secret;
use libretrv_codec::generated::exe_103_457 as wire;

use super::auth::net_nm;

/// `NM_LOOT_ANNOUNCEMENT` f3, the line's colour: red.
const LOOT_COLOUR: i32 = -16_777_216;

/// A colour of red, green and blue as the lines carry it.
#[must_use]
pub(crate) fn packed_colour([red, green, blue]: [u8; 3]) -> i32 {
    i32::from_be_bytes([red, green, blue, 0])
}

/// `NM_LOOT_ANNOUNCEMENT`: the player of social id `looter` named `name` looted `item` (a prefab
/// path) from the box `source` (a prefab path).
#[must_use]
pub(crate) fn loot_announcement(
    connection: u64,
    (looter, name): (u32, &str),
    (item, source): (&str, &str),
    channel: &str,
    window: bool,
) -> RawMessage {
    net_nm(
        connection,
        wire::NmLootAnnouncement {
            unknown_0: Some(looter),
            player_name: Secret::new(name.to_owned()),
            item_path: item.to_owned(),
            unknown_3: Some(LOOT_COLOUR),
            unknown_4: Some(-1),
            unknown_5: (!window).then_some(true),
            unknown_6: window.then_some(true),
            channel_name: channel.to_owned(),
            source_path: source.to_owned(),
            ..wire::NmLootAnnouncement::default()
        },
    )
}

/// `MAX_LEVEL_BROADCAST`, or `PRIME_LEVEL_BROADCAST` with `prime`, the Paragon level: the player of
/// social id `player` named `name` reached its max level, or that prime level, as the class
/// shown `class`.
#[must_use]
pub(crate) fn level_broadcast(
    connection: u64,
    (player, name): (i64, &str),
    class: &str,
    (colour, channel): (i32, &str),
    prime: Option<i64>,
) -> RawMessage {
    let (name, class, channel) = (name.to_owned(), class.to_owned(), channel.to_owned());
    let Some(level) = prime else {
        let max = wire::MaxLevelBroadcast {
            unknown_0: Some(player),
            unknown_1: Some(Secret::new(name)),
            unknown_2: Some(-1),
            unknown_3: Some(Secret::new(class)),
            unknown_4: Some(colour),
            unknown_5: Some(Secret::new(channel)),
            ..wire::MaxLevelBroadcast::default()
        };
        return net_nm(connection, max);
    };
    let prime = wire::PrimeLevelBroadcast {
        unknown_0: Some(player),
        unknown_1: Some(Secret::new(name)),
        unknown_2: Some(-1),
        unknown_3: Some(Secret::new(class)),
        unknown_4: Some(colour),
        unknown_5: Some(Secret::new(channel)),
        unknown_6: Some(level),
        ..wire::PrimeLevelBroadcast::default()
    };
    net_nm(connection, prime)
}

/// `FRIEND_STATUS` (0x079ECF9B), a phone's line: the text of key `key` with `args` as its `{0}`,
/// `{1}` (`FUN_1407f4c10`) in the colour `colour`. It is shown in the window (component 0x37D)
/// unless the recipient ignores the sender's social id `sender` (`FUN_1402ee4a0`). With f3 it is
/// put on `#BROADCAST` in chat too. Seen (17 in aw, cl and tf): f3 true, two args.
#[must_use]
pub(crate) fn phone_line(
    connection: u64,
    sender: i64,
    (key, colour): (&str, i32),
    args: &[String],
) -> RawMessage {
    net_nm(
        connection,
        wire::FriendStatus {
            unknown_0: Some(sender),
            unknown_1: Some(Secret::new(key.to_owned())),
            unknown_2: Some(colour),
            unknown_3: Some(true),
            unknown_4: Some(args.iter().cloned().map(Secret::new).collect()),
            ..wire::FriendStatus::default()
        },
    )
}
