//! The committed `protocol/` tree loads cleanly and agrees with the seed it was converted from.

use std::path::PathBuf;

use libretrv_schema::{
    Catalog, Confidence, Connection, Direction, FieldKind, ForceWire, MessageRole, Sensitivity,
    TypeScope, derive_version_check,
};
use serde_norway::Value;

fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn catalog() -> Catalog {
    match Catalog::load(workspace().join("protocol")) {
        Ok(catalog) => catalog,
        Err(err) => panic!("protocol/ does not load:\n{err}"),
    }
}

fn seed() -> Value {
    let text = std::fs::read_to_string(workspace().join("protocol/seeds/p1-messages.yaml"))
        .expect("seed readable");
    serde_norway::from_str(&text).expect("seed parses")
}

fn seed_list<'a>(seed: &'a Value, key: &str) -> &'a Vec<Value> {
    seed.get(key)
        .and_then(Value::as_sequence)
        .expect("seed list")
}

#[test]
fn catalog_loads() {
    let catalog = catalog();
    // STABLE-103-455-A-339046 (S1) and the patches 103-457 (2026-10-21), 103-459 (2026-10-28),
    // 103-467 (2026-11-21), 103-473 (2026-11-24) and 103-475 (2026-12-04).
    assert_eq!(catalog.profiles().count(), 6);
    // p1-103-455 is checked in tests/p1_103_455.rs, exe-103-457 in tests/exe_103_457.rs.
    assert_eq!(catalog.schema_sets().count(), 3);
    let set = catalog.schema_set("p1-103-453").expect("set");
    assert_eq!(set.types().count(), 40);
    assert_eq!(set.inner_types().count(), 8);
    assert_eq!(set.messages().count(), 48);
}

#[test]
fn type_ids_and_exe_hits_match_the_seed() {
    let catalog = catalog();
    let set = catalog.schema_set("p1-103-453").expect("set");
    let seed = seed();
    for (key, scope) in [
        ("types", TypeScope::TopLevel),
        ("inner_types", TypeScope::Inner),
    ] {
        for entry in seed_list(&seed, key) {
            let name = entry.get("name").and_then(Value::as_str).expect("name");
            let id = entry.get("id").and_then(Value::as_u64).expect("id");
            let hits = entry
                .get("exe_le32_hits")
                .and_then(Value::as_u64)
                .expect("hits");
            let def = set
                .type_by_name(name)
                .unwrap_or_else(|| panic!("{name} missing"));
            assert_eq!(u64::from(def.id), id, "{name}");
            assert_eq!(def.scope, scope, "{name}");
            assert_eq!(def.provenance.exe_hits.map(u64::from), Some(hits), "{name}");
            assert!(
                def.provenance.verified_on.is_empty(),
                "{name}: nothing is verified yet"
            );
            let direction = entry
                .get("direction")
                .and_then(Value::as_str)
                .expect("direction");
            let expected = match direction {
                "c2s" => Direction::C2s,
                "s2c" => Direction::S2c,
                "both" => Direction::Both,
                _ => Direction::Unknown,
            };
            assert_eq!(def.direction, expected, "{name}");
            if scope == TypeScope::TopLevel {
                assert_eq!(set.type_by_id(def.id).map(|t| t.name.as_str()), Some(name));
                assert_eq!(
                    set.message_by_id(def.id).map(|m| m.role),
                    Some(MessageRole::TopLevel(def.id))
                );
            }
        }
    }
}

#[test]
fn every_seed_field_is_present() {
    let catalog = catalog();
    let set = catalog.schema_set("p1-103-453").expect("set");
    let seed = seed();
    let mut checked = 0;
    for key in ["messages", "inner_messages"] {
        let messages = seed.get(key).and_then(Value::as_mapping).expect("messages");
        for (name, body) in messages {
            let name = name.as_str().expect("name");
            let def = set
                .message(name)
                .unwrap_or_else(|| panic!("{name} missing"));
            for field in body
                .get("fields")
                .and_then(Value::as_sequence)
                .expect("fields")
            {
                let field_name = field
                    .get("name")
                    .and_then(Value::as_str)
                    .expect("field name");
                match field.get("num").and_then(Value::as_u64) {
                    Some(num) => {
                        let ours = def
                            .field_by_name(field_name)
                            .unwrap_or_else(|| panic!("{name}.{field_name}"));
                        assert_eq!(u64::from(ours.num), num, "{name}.{field_name}");
                    }
                    None => assert!(
                        def.unnumbered_fields.iter().any(|f| f.name == field_name),
                        "{name}.{field_name} should be an unnumbered field"
                    ),
                }
                checked += 1;
            }
        }
    }
    assert!(checked > 50, "only {checked} seed fields seen");
}

#[test]
fn sensitive_fields_are_marked() {
    let catalog = catalog();
    let set = catalog.schema_set("p1-103-453").expect("set");
    let mark = |message: &str, field: &str| {
        set.message(message)
            .and_then(|m| m.field_by_name(field))
            .map(|f| f.sensitive)
            .unwrap_or_else(|| panic!("{message}.{field}"))
    };
    assert_eq!(mark("AUTH_LOGIN", "ticket_xml"), Sensitivity::Secret);
    assert_eq!(mark("AUTH_LOGIN", "signature"), Sensitivity::Secret);
    assert_eq!(mark("AUTH_LOGIN", "account_id"), Sensitivity::AccountId);
    assert_eq!(mark("WORLD_LOGIN", "ticket_xml"), Sensitivity::Secret);
    assert_eq!(mark("WORLD_LOGIN", "signature"), Sensitivity::Secret);
    assert_eq!(mark("WORLD_LOGIN", "account_id"), Sensitivity::AccountId);
    assert_eq!(mark("WORLD_HANDSHAKE", "email"), Sensitivity::Personal);
    assert_eq!(
        mark("WORLD_HANDSHAKE", "account_id"),
        Sensitivity::AccountId
    );
    assert_eq!(
        mark("WORLD_POST_LOGIN_ACK", "account_id"),
        Sensitivity::AccountId
    );
    assert_eq!(
        mark("SD_LOGIN_FOLLOWUP", "account_id"),
        Sensitivity::AccountId
    );
    assert_eq!(mark("AUTH_RESP1", "resp1_token"), Sensitivity::Secret);

    let login = set.message("AUTH_LOGIN").expect("AUTH_LOGIN");
    let account = login.field(2).expect("field 2");
    assert_eq!(
        account.force_wire,
        Some(ForceWire::Varint),
        "P1 always writes tag 0x13"
    );
    assert_eq!(
        set.message("AUTH_RESP2")
            .map(|m| m.unknown_fields_sensitive),
        Some(Sensitivity::Secret)
    );
}

#[test]
fn envelopes_resolve_inner_types() {
    let catalog = catalog();
    let set = catalog.schema_set("p1-103-453").expect("set");
    let session = set.message("AUTH_SESSION_DATA").expect("AUTH_SESSION_DATA");
    let env = session.envelope.as_ref().expect("envelope");
    assert_eq!((env.payload_field, env.type_field), (1, 2));
    assert_eq!(
        session.field(1).map(|f| &f.kind),
        Some(&FieldKind::EnvelopePayload)
    );
    assert_eq!(
        set.inner_message(env, 0x0B2B_FF4C).map(|m| m.name.as_str()),
        Some("SD_LOGIN_FOLLOWUP")
    );
    assert_eq!(
        set.inner_message(env, 0x087E_D254).map(|m| m.name.as_str()),
        Some("SD_SET_USERNAME")
    );
    let nm = set
        .message("NET_NM")
        .and_then(|m| m.envelope.as_ref())
        .expect("NET_NM envelope");
    // The same id means different things depending on the envelope (and at top level).
    assert_eq!(
        set.inner_message(nm, 0x087E_D254).map(|m| m.name.as_str()),
        Some("NM_USERNAME")
    );
    assert_eq!(
        set.type_by_id(0x087E_D254).map(|t| t.name.as_str()),
        Some("AUTH_USER_ACK_REQ")
    );
    assert!(set.inner_message(nm, 0x0B2B_FF4C).is_none());
}

#[test]
fn profile_lookups() {
    let catalog = catalog();
    let build = "STABLE-103-455-A-339046";
    let profile = catalog.profile(build).expect("profile");
    assert_eq!(profile.schema_set, "p1-103-455");
    assert_eq!(profile.manifest_version, build);
    assert_eq!(profile.version_check.value, "STABLE-103-455");
    assert_eq!(profile.version_check.status, Confidence::Confirmed);
    assert_eq!(
        derive_version_check(&profile.manifest_version).as_deref(),
        Some(profile.version_check.value.as_str())
    );
    let exe = "01832DE75604E77E83713ACF8A6489947DD6064D2F190B6BCDE1C9FDF7F56027";
    assert_eq!(
        catalog.profile_by_exe_sha256(exe).map(|p| p.build.as_str()),
        Some(build)
    );
    assert!(catalog.profile_by_exe_sha256(&"0".repeat(64)).is_none());
    assert_eq!(
        catalog
            .profile_by_version_check("stable-103-455")
            .map(|p| p.build.as_str()),
        Some(build)
    );
    assert!(catalog.profile_by_version_check("STABLE-103-453").is_none());
    assert_eq!(
        catalog
            .profile_by_manifest_version(build)
            .map(|p| p.build.as_str()),
        Some(build)
    );
    let (_, set) = catalog.resolve(build).expect("resolve");
    assert_eq!(set.name(), "p1-103-455");

    assert_eq!(profile.framing.key.offset, 0x010D_FED0);
    assert_eq!(profile.framing.iv.offset, 0x010D_FEE0);
    assert_eq!(profile.framing.key.len, 16);
    assert_eq!(
        profile.framing.key.sha256,
        "f61a6c5e0f2aec78d799b485fd78b39d4ddd02a78ec295fa89523aa66f437be2"
    );

    let registry = profile.exe_registry.as_ref().expect("registry");
    assert_eq!(registry.total, 429);
    assert_eq!(registry.unnamed.len(), 359);
    // 70 ids the schema set names occur in the exe: 359 + 70 = 429.
    let named_present: std::collections::BTreeSet<u32> = set
        .types()
        .chain(set.inner_types())
        .filter(|t| t.provenance.exe_hits.unwrap_or(0) > 0)
        .map(|t| t.id)
        .collect();
    assert_eq!(named_present.len() + registry.unnamed.len(), 429);
}

/// The 103-457 profile, which the real client patched to on 2026-10-21, resolves to schema set
/// exe-103-457 by its exe digest and its version check; that set names every id the exe registers,
/// so the profile's registry lists none unnamed.
#[test]
fn the_457_profile_resolves_to_exe_103_457() {
    let catalog = catalog();
    let build = "STABLE-103-457-A-339204";
    let profile = catalog.profile(build).expect("profile");
    assert_eq!(profile.schema_set, "exe-103-457");
    assert_eq!(profile.version_check.value, "STABLE-103-457");
    let exe = "9b482316d5512f196fbe4d49288167e3479e13a6a335791cce10152a3a2828a0";
    assert_eq!(
        catalog.profile_by_exe_sha256(exe).map(|p| p.build.as_str()),
        Some(build)
    );
    assert_eq!(
        catalog
            .profile_by_version_check("STABLE-103-457")
            .map(|p| p.build.as_str()),
        Some(build)
    );
    let (_, set) = catalog.resolve(build).expect("resolve");
    assert_eq!(set.name(), "exe-103-457");
    let registry = profile.exe_registry.as_ref().expect("registry");
    assert!(registry.unnamed.is_empty());
    assert_eq!(registry.total, 429);
    // The 103-455 profile keeps its own set and registry.
    let (_, old) = catalog.resolve("STABLE-103-455-A-339046").expect("resolve");
    assert_eq!(old.name(), "p1-103-455");
}

#[test]
fn connections_follow_the_seed() {
    let catalog = catalog();
    let set = catalog.schema_set("p1-103-453").expect("set");
    let conn = |name: &str| {
        set.type_by_name(name)
            .map(|t| (t.connection, t.also_on.clone()))
    };
    assert_eq!(conn("NET_KEEPALIVE"), Some((Connection::Any, vec![])));
    assert_eq!(
        conn("WORLD_XC_CHALLENGE"),
        Some((Connection::World, vec![Connection::Mapdata]))
    );
    assert_eq!(
        conn("WORLD_POST_LOGIN_ACK"),
        Some((Connection::Mapdata, vec![]))
    );
    assert_eq!(conn("SD_LOGIN_FOLLOWUP"), Some((Connection::As, vec![])));
}

#[test]
fn layouts_that_can_hold_sensitive_values() {
    let catalog = catalog();
    let set = catalog.schema_set("p1-103-453").expect("set");
    let holds = |name: &str| set.holds_sensitive(set.message(name).expect(name));
    // Marked fields, sensitive unknown fields, and envelopes through their inner types.
    for name in [
        "AUTH_LOGIN",
        "AUTH_RESP2",
        "AUTH_SESSION_DATA",
        "NET_NM",
        "NM_USERNAME",
        "WORLD_POST_LOGIN_ACK",
    ] {
        assert!(holds(name), "{name}");
    }
    for name in [
        "WORLD_READY",
        "WORLD_CHANNEL_JOIN",
        "WORLD_NET_EVENT",
        "NM_WORLD_INFO",
    ] {
        assert!(!holds(name), "{name}");
    }
}
