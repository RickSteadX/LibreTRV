//! Schema set p1-103-455 loads, and it differs from p1-103-453 by exactly the edits of
//! docs/research/s1-gameplay-messages.md section 11 (S1 golden 20261019T153155Z_s1).

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use trove_schema::{
    BlobPart, Catalog, Connection, ConstValue, Direction, FieldKind, IntType, MessageRole,
    SchemaSet, Sensitivity, TypeScope,
};

const BUILD: &str = "STABLE-103-455-A-339046";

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

fn int(ty: IntType) -> FieldKind {
    FieldKind::Int {
        ty,
        enum_name: None,
    }
}

#[test]
fn set_loads() {
    let catalog = catalog();
    let set = set(&catalog);
    assert_eq!(set.types().count(), 52);
    assert_eq!(set.inner_types().count(), 18);
    assert_eq!(set.messages().count(), 70);
    assert_eq!(
        catalog.profile(BUILD).map(|p| p.schema_set.as_str()),
        Some("p1-103-455")
    );
}

/// The map-data forms read from the s1b entry file (docs/showcase.md): column overrides, the block
/// change and the manifest, all geometry, so redaction keeps them in clear.
#[test]
fn map_data_overrides_and_manifest() {
    let catalog = catalog();
    let set = set(&catalog);
    let overrides = FieldKind::Struct {
        message: Some("MAPDATA_CHUNK_OVERRIDES".into()),
    };
    assert_eq!(kind(set, "MAPDATA_BLOCK_CHANGE", "overrides"), &overrides);
    assert_eq!(
        kind(set, "WORLD_MAP_DATA", "overrides"),
        &FieldKind::List {
            items: Box::new(overrides)
        }
    );
    assert_eq!(
        kind(set, "MAPDATA_COLUMN_MANIFEST", "columns"),
        &FieldKind::List {
            items: Box::new(FieldKind::Struct {
                message: Some("MAPDATA_COLUMN_REF".into())
            })
        }
    );
    assert_eq!(
        kind(set, "MAPDATA_CHUNK_OVERRIDES", "unknown_4"),
        &FieldKind::List {
            items: Box::new(FieldKind::Any)
        }
    );
    for name in [
        "WORLD_MAP_DATA",
        "MAPDATA_BLOCK_CHANGE",
        "MAPDATA_CHUNK_OVERRIDES",
        "MAPDATA_COLUMN_MANIFEST",
        "MAPDATA_COLUMN_REF",
    ] {
        let def = set.message(name).expect(name);
        assert!(!set.holds_sensitive(def), "{name}");
        assert_eq!(def.unknown_fields_sensitive, Sensitivity::None, "{name}");
    }
}

/// Top-level ids added, removed and renamed against p1-103-453, as `trovecap schemadiff` lists them.
#[test]
fn type_table_diff_against_p1_103_453() {
    let catalog = catalog();
    let old: BTreeMap<u32, String> = catalog
        .schema_set("p1-103-453")
        .expect("p1-103-453")
        .types()
        .map(|t| (t.id, t.name.clone()))
        .collect();
    let new: BTreeMap<u32, String> = set(&catalog)
        .types()
        .map(|t| (t.id, t.name.clone()))
        .collect();
    let added: BTreeSet<u32> = new
        .keys()
        .filter(|id| !old.contains_key(id))
        .copied()
        .collect();
    let removed: BTreeSet<u32> = old
        .keys()
        .filter(|id| !new.contains_key(id))
        .copied()
        .collect();
    let renamed: BTreeMap<u32, (&str, &str)> = new
        .iter()
        .filter_map(|(id, name)| {
            old.get(id)
                .filter(|o| *o != name)
                .map(|o| (*id, (o.as_str(), name.as_str())))
        })
        .collect();
    assert_eq!(
        added,
        BTreeSet::from([
            0x0029_2A4A,
            0x004D_BA16,
            0x02A1_978C,
            0x04FC_4D4C,
            0x04FD_14B3,
            0x0688_C5F2,
            0x0804_2A46,
            0x0838_0FE1,
            0x0878_37A2,
            0x08A6_C239,
            0x096A_13A9,
            0x0AA4_01B5,
            0x0D1C_A89F,
            0x0F1C_50FA,
        ])
    );
    // AUTH_VERSION_REJECTED and WORLD_PACKET_DISPATCH: 0 exe hits, never seen.
    assert_eq!(removed, BTreeSet::from([0x01AE_6A33, 0x0C66_FA4F]));
    assert_eq!(
        renamed,
        BTreeMap::from([
            (0x005B_E008, ("AUTH_RECV_LOGIN", "NM_RECV_LOGIN")),
            (0x087E_D254, ("AUTH_USER_ACK_REQ", "NM_USERNAME")),
            (0x0A2F_0061, ("AUTH_QUEUE", "NM_LOGIN_QUEUE")),
            (0x0D5E_6671, ("WORLD_POSITION_UPDATE", "MAPDATA_PING")),
            (0x0DFA_778D, ("AUTH_VERSION_ERROR", "AUTH_LOGOUT")),
            (0x0E0C_B65E, ("WORLD_ROTATION_UPDATE", "AUTH_PING")),
        ])
    );
}

#[test]
fn renamed_types_have_their_observed_roles() {
    let catalog = catalog();
    let set = set(&catalog);
    let role = |id: u32| {
        set.type_by_id(id)
            .map(|t| (t.name.as_str(), t.direction, t.connection))
    };
    assert_eq!(
        role(0x0D5E_6671),
        Some(("MAPDATA_PING", Direction::Both, Connection::Mapdata))
    );
    assert_eq!(
        role(0x0E0C_B65E),
        Some(("AUTH_PING", Direction::Both, Connection::As))
    );
    assert_eq!(
        role(0x0DFA_778D),
        Some(("AUTH_LOGOUT", Direction::C2s, Connection::As))
    );
    let keepalive = set.type_by_name("NET_KEEPALIVE").expect("NET_KEEPALIVE");
    assert_eq!(keepalive.connection, Connection::As);
    for name in ["WORLD_XC_CHALLENGE", "WORLD_XC_RESPONSE"] {
        let t = set.type_by_name(name).expect(name);
        assert_eq!(
            (t.connection, t.also_on.as_slice()),
            (Connection::World, &[][..])
        );
    }
}

/// One entry per id, valid in every scope: the id has a single type, and every envelope that lists it
/// resolves it to that type.
#[test]
fn one_entry_per_id() {
    let catalog = catalog();
    let set = set(&catalog);
    let session = set
        .message("AUTH_SESSION_DATA")
        .and_then(|m| m.envelope.as_ref())
        .expect("AUTH_SESSION_DATA envelope");
    let nm = set
        .message("NET_NM")
        .and_then(|m| m.envelope.as_ref())
        .expect("NET_NM envelope");
    for (id, name) in [
        (0x0A2F_0061, "NM_LOGIN_QUEUE"),
        (0x005B_E008, "NM_RECV_LOGIN"),
        (0x087E_D254, "NM_USERNAME"),
        (0x0838_0FE1, "CHAT_MESSAGE"),
    ] {
        let defs: Vec<&str> = set
            .types()
            .chain(set.inner_types())
            .filter(|t| t.id == id)
            .map(|t| t.name.as_str())
            .collect();
        assert_eq!(defs, [name], "0x{id:08X}");
        assert_eq!(
            set.type_by_id(id).map(|t| t.scope),
            Some(TypeScope::TopLevel)
        );
        assert_eq!(
            set.inner_message(nm, id).map(|m| m.name.as_str()),
            Some(name)
        );
        assert_eq!(
            set.embedded_message(id).map(|m| m.name.as_str()),
            Some(name)
        );
    }
    assert_eq!(
        set.inner_message(session, 0x087E_D254)
            .map(|m| m.name.as_str()),
        Some("NM_USERNAME")
    );
    for name in [
        "SD_SET_USERNAME",
        "AUTH_QUEUE",
        "AUTH_RECV_LOGIN",
        "AUTH_USER_ACK_REQ",
    ] {
        assert!(set.type_by_name(name).is_none(), "{name}");
        assert!(set.message(name).is_none(), "{name}");
    }
}

/// Every inner type id S1 showed in an envelope resolves (docs/research/s2b-s7a-login-anatomy.md sections
/// 2.5 and 2.6), so a decode of the golden reports no "inner type not carried".
#[test]
fn envelopes_carry_every_inner_type_s1_showed() {
    let catalog = catalog();
    let set = set(&catalog);
    let envelope = |name: &str| {
        set.message(name)
            .and_then(|m| m.envelope.as_ref())
            .unwrap_or_else(|| panic!("{name}"))
    };
    let nm = envelope("NET_NM");
    for (id, name) in [
        (0x010B_D186, "NM_REQUEST_NAME"),
        (0x0A2F_0061, "NM_LOGIN_QUEUE"),
        (0x005B_E008, "NM_RECV_LOGIN"),
        (0x087E_D254, "NM_USERNAME"),
        (0x035C_79B1, "NM_ACK"),
        (0x00B1_D821, "NM_ACCOUNT_ID"),
        (0x0EC8_5F8C, "CHANNEL_JOIN"),
        (0x00ED_ABB2, "NM_CHANNEL_LEFT"),
        (0x0AB9_13FB, "NM_WORLD_INFO"),
        (0x0838_0FE1, "CHAT_MESSAGE"),
        (0x0836_B4C2, "NM_WORD_LIST"),
        (0x09CE_8109, "NM_SOCIAL_LIST"),
        (0x059D_BB6A, "NM_LOOT_ANNOUNCEMENT"),
    ] {
        assert_eq!(
            set.inner_message(nm, id).map(|m| m.name.as_str()),
            Some(name)
        );
    }
    assert_eq!(nm.inner.len(), 13);
    let session = envelope("AUTH_SESSION_DATA");
    for (id, name) in [
        (0x0B2B_FF4C, "SD_LOGIN_FOLLOWUP"),
        (0x05B7_E25A, "SD_SET_PRESENCE"),
        (0x09A4_90F1, "SD_SET_LANGUAGE"),
        (0x0EC8_5F8C, "CHANNEL_JOIN"),
        (0x0798_C554, "SD_SEND_CHAT"),
        (0x0354_E120, "SD_ATLAS_JOIN"),
    ] {
        assert_eq!(
            set.inner_message(session, id).map(|m| m.name.as_str()),
            Some(name)
        );
    }
    // SOCIAL_ENTRY only travels embedded in NM_SOCIAL_LIST.
    assert!(set.inner_message(nm, 0x0C4F_BF93).is_none());
    assert_eq!(
        set.embedded_message(0x0C4F_BF93)
            .map(|m| (m.name.as_str(), m.role)),
        Some(("SOCIAL_ENTRY", MessageRole::Inner(0x0C4F_BF93)))
    );
}

#[test]
fn doubles_structs_and_lists() {
    let catalog = catalog();
    let set = set(&catalog);
    assert_eq!(kind(set, "AUTH_PING", "clock"), &FieldKind::F64);
    assert_eq!(kind(set, "MAPDATA_PING", "seconds"), &FieldKind::F64);
    assert_eq!(
        kind(set, "WORLD_LEADERBOARD_ENTRIES", "unknown_6"),
        &FieldKind::F64
    );
    assert_eq!(
        kind(set, "SD_SEND_CHAT", "chat"),
        &FieldKind::Struct {
            message: Some("CHAT_MESSAGE".into())
        }
    );
    assert_eq!(
        kind(set, "NM_SOCIAL_LIST", "entries"),
        &FieldKind::List {
            items: Box::new(FieldKind::Struct {
                message: Some("SOCIAL_ENTRY".into())
            })
        }
    );
    let ping = set.message("MAPDATA_PING").expect("MAPDATA_PING");
    assert!(
        ping.field(0).is_some_and(|f| f.optional),
        "the first ping is empty"
    );
    let quaternion = set
        .enum_def("net_event_param_kind")
        .and_then(|e| e.name_of(9));
    assert_eq!(quaternion, Some("quaternion"));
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

#[test]
fn signed_world_ids_and_constants() {
    let catalog = catalog();
    let set = set(&catalog);
    for (message, field) in [
        ("NM_WORLD_INFO", "world_id"),
        ("WORLD_CHANNEL_JOIN", "channel_id"),
        ("WORLD_DATA", "world_id"),
        ("SD_JOIN_WORLD", "world_id"),
        ("WORLD_SPAWN_ENTITY", "unknown_7"),
    ] {
        assert_eq!(
            kind(set, message, field),
            &int(IntType::I64),
            "{message}.{field}"
        );
    }
    // The constants S1 showed, required so that the generated defaults carry them.
    let constant = |message: &str| {
        let field = set
            .message(message)
            .and_then(|m| m.field(0))
            .expect(message);
        assert!(!field.optional, "{message}");
        field.const_value.clone()
    };
    assert_eq!(constant("WORLD_CHANNEL_JOIN2"), Some(ConstValue::Int(192)));
    assert_eq!(
        constant("WORLD_POST_LOGIN_ACK_ACK"),
        Some(ConstValue::Bool(true))
    );
    assert_eq!(
        constant("WORLD_PRE_CHALLENGE"),
        Some(ConstValue::Bytes(vec![
            0x3e, 0x50, 0x00, 0x04, 0x00, 0x14, 0x02, 0x24, 0x0a, 0x34, 0x12, 0x44, 0x14, 0x08,
            0xbe, 0x01, 0x00, 0x00, 0x08, 0x1e
        ]))
    );
    let atlas = set.message("SD_ATLAS_JOIN").expect("SD_ATLAS_JOIN");
    assert_eq!(
        atlas.fields.iter().map(|f| f.num).collect::<Vec<_>>(),
        [0, 1, 8, 9, 10]
    );
    assert!(atlas.fields.iter().all(|f| f.const_value.is_none()));
    let followup = set.message("SD_LOGIN_FOLLOWUP").expect("SD_LOGIN_FOLLOWUP");
    assert!(followup.unnumbered_fields.is_empty());
    assert_eq!(
        followup.fields.iter().map(|f| f.num).collect::<Vec<_>>(),
        [0, 1, 2, 4]
    );
}

/// The official encoders omit zero integers and false booleans, so a field S1 showed must not be
/// required: every integer and boolean of the messages this set adds is optional. (Constants the senders
/// always wrote are required, but none is in a new message.)
#[test]
fn added_integers_are_optional() {
    let catalog = catalog();
    let old = catalog.schema_set("p1-103-453").expect("p1-103-453");
    let set = set(&catalog);
    let mut checked = 0;
    for msg in set.messages().filter(|m| old.message(&m.name).is_none()) {
        for field in &msg.fields {
            if matches!(field.kind, FieldKind::Int { .. } | FieldKind::Bool) {
                assert!(field.optional, "{}.{}", msg.name, field.name);
                checked += 1;
            }
        }
    }
    assert!(checked >= 35, "only {checked} fields");
}

/// Every type S1 carried names the build in `verified_on`, every id is registered in the exe, and the
/// profile's registry of unnamed ids no longer lists the ids this set names (their hit counts live here).
#[test]
fn provenance() {
    let catalog = catalog();
    let set = set(&catalog);
    let registry = catalog
        .profile(BUILD)
        .and_then(|p| p.exe_registry.as_ref())
        .expect("exe registry");
    let old = catalog.schema_set("p1-103-453").expect("p1-103-453");
    for t in set.types().chain(set.inner_types()) {
        let expected: &[&str] = if t.name == "SD_JOIN_WORLD" {
            &[]
        } else {
            &[BUILD]
        };
        assert_eq!(t.provenance.verified_on, expected, "{}", t.name);
        assert!(t.provenance.exe_hits.is_some_and(|h| h >= 2), "{}", t.name);
        let named_before = old.types().chain(old.inner_types()).any(|o| o.id == t.id);
        assert!(!registry.unnamed.contains_key(&t.id), "{}", t.name);
        if !named_before {
            assert!(t.provenance.source.contains("S1"), "{}", t.name);
        }
    }
}
