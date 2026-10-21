//! Names of the top-level message types of the schema set, for traces and events.

use crate::choices::msgs;

/// The schema name of a top-level type id.
#[must_use]
pub fn type_name(type_id: u32) -> Option<&'static str> {
    msgs::type_name(type_id)
}

#[cfg(test)]
mod tests {
    use trove_codec::Message;

    use super::*;

    #[test]
    fn the_schema_sets_names_are_used() {
        assert_eq!(type_name(0x0609_C1E0), Some("AUTH_HANDSHAKE"));
        assert_eq!(type_name(0x024E_CA24), Some("NET_KEEPALIVE"));
        // S1's renames (login §3.4, §3.5; game §8.4, §9).
        assert_eq!(type_name(0x0DFA_778D), Some("AUTH_LOGOUT"));
        assert_eq!(type_name(0x0E0C_B65E), Some("AUTH_PING"));
        assert_eq!(type_name(0x0D5E_6671), Some("MAPDATA_PING"));
        assert_eq!(type_name(0x0AA4_01B5), Some("WORLD_PLAYER_REMOVED"));
        assert_eq!(
            type_name(msgs::WorldPlayerFullData::TYPE_ID),
            Some("WORLD_PLAYER_FULL_DATA")
        );
        assert_eq!(type_name(0xDEAD_BEEF), None);
    }
}
