//! Names of the top-level message types of the schema set, for traces and events.

use trove_codec::Message;

use crate::choices::msgs::{
    AuthHandshake, AuthHandshakeAck, AuthLogin, AuthQueue, AuthRecvLogin, AuthResp1, AuthResp2,
    AuthSessionData, AuthUserAckReq, AuthVersionError, AuthVersionRejected, NetKeepalive, NetNm,
    WorldChannelJoin, WorldChannelJoin2, WorldData, WorldEntityPosition, WorldEntityUpdate,
    WorldHandshake, WorldHandshakeAck, WorldHandshakeDone, WorldLeaderboardEntries,
    WorldLocalPlayerLoaded, WorldLocalizedNotice, WorldLogin, WorldLoginFinished, WorldMapData,
    WorldMarketListings, WorldNetEvent, WorldPacketDispatch, WorldPlayerFullData,
    WorldPositionUpdate, WorldPostLoginAck, WorldPostLoginAckAck, WorldPreChallenge, WorldReady,
    WorldRotationUpdate, WorldSpawnEntity, WorldXcChallenge, WorldXcResponse,
};

macro_rules! table {
    ($($ty:ident),* $(,)?) => {
        &[$((<$ty as Message>::TYPE_ID, <$ty as Message>::NAME)),*]
    };
}

/// Every top-level type of the schema set (40), id and name.
const TOP_LEVEL: &[(u32, &str)] = table!(
    AuthHandshake,
    AuthHandshakeAck,
    AuthLogin,
    AuthQueue,
    AuthRecvLogin,
    AuthResp1,
    AuthResp2,
    AuthSessionData,
    AuthUserAckReq,
    AuthVersionError,
    AuthVersionRejected,
    NetKeepalive,
    NetNm,
    WorldChannelJoin,
    WorldChannelJoin2,
    WorldData,
    WorldEntityPosition,
    WorldEntityUpdate,
    WorldHandshake,
    WorldHandshakeAck,
    WorldHandshakeDone,
    WorldLeaderboardEntries,
    WorldLocalPlayerLoaded,
    WorldLocalizedNotice,
    WorldLogin,
    WorldLoginFinished,
    WorldMapData,
    WorldMarketListings,
    WorldNetEvent,
    WorldPacketDispatch,
    WorldPlayerFullData,
    WorldPositionUpdate,
    WorldPostLoginAck,
    WorldPostLoginAckAck,
    WorldPreChallenge,
    WorldReady,
    WorldRotationUpdate,
    WorldSpawnEntity,
    WorldXcChallenge,
    WorldXcResponse,
);

/// The schema name of a top-level type id.
#[must_use]
pub fn type_name(type_id: u32) -> Option<&'static str> {
    TOP_LEVEL
        .iter()
        .find(|(id, _)| *id == type_id)
        .map(|(_, name)| *name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_forty_types_are_named_once() {
        assert_eq!(TOP_LEVEL.len(), 40);
        let mut ids: Vec<u32> = TOP_LEVEL.iter().map(|(id, _)| *id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 40);
        assert_eq!(type_name(0x0609_C1E0), Some("AUTH_HANDSHAKE"));
        assert_eq!(type_name(0x024E_CA24), Some("NET_KEEPALIVE"));
        assert_eq!(type_name(0xDEAD_BEEF), None);
    }
}
