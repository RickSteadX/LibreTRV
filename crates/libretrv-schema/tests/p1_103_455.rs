//! The privacy marks of schema set p1-103-455, with which trvcap redacts the October goldens
//! (docs/research/s1-gameplay-messages.md section 11, S1 golden 20261019T153155Z_s1).

use std::path::PathBuf;

use libretrv_schema::{BlobPart, Catalog, FieldKind, SchemaSet, Sensitivity};

fn catalog() -> Catalog {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol");
    match Catalog::load(root) {
        Ok(catalog) => catalog,
        Err(err) => panic!("protocol/ does not load:\n{err}"),
    }
}

fn set(catalog: &Catalog) -> &SchemaSet {
    catalog.schema_set("p1-103-455").expect("p1-103-455")
}

fn kind<'a>(set: &'a SchemaSet, message: &str, field: &str) -> &'a FieldKind {
    &set.message(message)
        .and_then(|m| m.field_by_name(field))
        .unwrap_or_else(|| panic!("{message}.{field}"))
        .kind
}

fn mark(set: &SchemaSet, message: &str, field: &str) -> Sensitivity {
    set.message(message)
        .and_then(|m| m.field_by_name(field))
        .map(|f| f.sensitive)
        .unwrap_or_else(|| panic!("{message}.{field}"))
}

/// The privacy marks of section 11 item 6, plus the leaderboard blob and the names inside entities.
#[test]
fn privacy_marks() {
    let catalog = catalog();
    let set = set(&catalog);
    for (message, field) in [
        ("CHAT_MESSAGE", "sender_name"),
        ("CHAT_MESSAGE", "text"),
        ("SOCIAL_ENTRY", "name"),
        ("NM_LOOT_ANNOUNCEMENT", "player_name"),
        ("NM_USERNAME", "name"),
        ("WORLD_LEADERBOARD_ENTRIES", "records"),
        ("WORLD_HANDSHAKE", "email"),
    ] {
        assert_eq!(
            mark(set, message, field),
            Sensitivity::Personal,
            "{message}.{field}"
        );
    }
    for (message, field) in [
        ("NM_ACCOUNT_ID", "account_id"),
        ("WORLD_PERMISSION_STATE", "account_id"),
        ("SD_ATLAS_JOIN", "account_id"),
        ("SD_LOGIN_FOLLOWUP", "account_id"),
        ("AUTH_LOGIN", "account_id"),
        ("WORLD_LOGIN", "account_id"),
    ] {
        assert_eq!(
            mark(set, message, field),
            Sensitivity::AccountId,
            "{message}.{field}"
        );
    }
    for (message, field) in [
        ("AUTH_LOGIN", "client_constant"),
        ("WORLD_LOGIN", "client_constant"),
        ("SD_LOGIN_FOLLOWUP", "client_constant"),
        ("SD_LOGIN_FOLLOWUP", "followup_token"),
        ("AUTH_RESP2", "followup_token"),
        ("AUTH_RESP2", "unknown_2"),
        ("SOCIAL_ENTRY", "id"),
        ("NM_LOOT_ANNOUNCEMENT", "unknown_0"),
        ("NM_USERNAME", "unknown_1"),
    ] {
        assert_eq!(
            mark(set, message, field),
            Sensitivity::Secret,
            "{message}.{field}"
        );
    }
    // The chat send's struct is not marked as a whole: CHAT_MESSAGE's own marks cover its text, and its
    // channel (the global channel every player shares) stays in clear. The text is free text.
    assert_eq!(mark(set, "SD_SEND_CHAT", "chat"), Sensitivity::None);
    assert_eq!(mark(set, "CHAT_MESSAGE", "channel"), Sensitivity::None);
    let free_text = |message: &str, field: &str| {
        set.message(message)
            .and_then(|m| m.field_by_name(field))
            .is_some_and(|f| f.free_text)
    };
    assert!(free_text("CHAT_MESSAGE", "text"));
    assert!(!free_text("CHAT_MESSAGE", "sender_name"));
    // Other players' names inside their entities: the zlib blob of WORLD_PLAYER_FULL_DATA wraps a layout
    // whose entity name is personal.
    let marks = set.blob_marks("ZlibReflectionBody");
    assert_eq!(
        marks
            .iter()
            .map(|m| (m.part, m.sensitive))
            .collect::<Vec<_>>(),
        [(BlobPart::EntityName, Sensitivity::Personal)]
    );
    assert_eq!(
        kind(set, "WORLD_PLAYER_FULL_DATA", "state"),
        &FieldKind::Blob {
            codec: "ZlibReflectionBody".into()
        }
    );
    // The own entity keeps all but its name: the client needs it to enter a world (S4).
    assert_eq!(
        kind(set, "WORLD_LOCAL_PLAYER_LOADED", "own_entity"),
        &FieldKind::Blob {
            codec: "ReflectionBody".into()
        }
    );
    assert_eq!(
        mark(set, "WORLD_LOCAL_PLAYER_LOADED", "own_entity"),
        Sensitivity::None
    );
    assert_eq!(
        set.blob_marks("ReflectionBody")
            .iter()
            .map(|m| (m.part, m.sensitive))
            .collect::<Vec<_>>(),
        [(BlobPart::EntityName, Sensitivity::Personal)]
    );
    // Layouts nobody has seen: whatever they carry is treated as personal.
    for name in ["WORLD_004DBA16", "WORLD_ZONE_STATE"] {
        let def = set.message(name).expect(name);
        assert!(def.fields.is_empty(), "{name}");
        assert_eq!(
            def.unknown_fields_sensitive,
            Sensitivity::Personal,
            "{name}"
        );
    }
    let holds = |name: &str| set.holds_sensitive(set.message(name).expect(name));
    for name in [
        "NET_NM",
        "AUTH_SESSION_DATA",
        "CHAT_MESSAGE",
        "NM_SOCIAL_LIST",
        "SD_SEND_CHAT",
        "NM_LOOT_ANNOUNCEMENT",
        "WORLD_PERMISSION_STATE",
        "WORLD_PLAYER_FULL_DATA",
    ] {
        assert!(holds(name), "{name}");
    }
    for name in ["AUTH_PING", "MAPDATA_PING", "NM_WORLD_INFO", "CHANNEL_JOIN"] {
        assert!(!holds(name), "{name}");
    }
}
