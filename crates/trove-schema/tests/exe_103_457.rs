//! Schema set exe-103-457 (docs/refactor.md step 1.4) against the FACT record it was written from: every
//! type and field of protocol/seeds/exe-103-457/messages.json with the exe's kind, every net event of
//! netevents.json, and every entry of p1-103-455 kept with its names, notes, examples and marks.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use serde_norway::Value;
use trove_schema::{
    Catalog, Connection, Direction, FieldDef, FieldKind, IntType, MessageDef, MessageRole,
    SchemaSet, Sensitivity, TypeDef, TypeScope,
};

const SET: &str = "exe-103-457";
const BUILD: &str = "STABLE-103-457-A-339204";

fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn catalog() -> Catalog {
    match Catalog::load(workspace().join("protocol")) {
        Ok(catalog) => catalog,
        Err(err) => panic!("protocol/ does not load:\n{err}"),
    }
}

fn set(catalog: &Catalog) -> &SchemaSet {
    catalog.schema_set(SET).expect("exe-103-457")
}

fn base(catalog: &Catalog) -> &SchemaSet {
    catalog.schema_set("p1-103-455").expect("p1-103-455")
}

/// A seed file of protocol/seeds/exe-103-457 (JSON, which the YAML parser reads too).
fn seed_file(name: &str) -> Value {
    let path = workspace().join("protocol/seeds/exe-103-457").join(name);
    let text = std::fs::read_to_string(&path).expect("seed readable");
    serde_norway::from_str(&text).expect("seed parses")
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("seed key {key}"))
}

fn address(text: &str) -> u64 {
    text.strip_prefix("0x")
        .and_then(|hex| u64::from_str_radix(hex, 16).ok())
        .unwrap_or_else(|| panic!("`{text}` is not an address"))
}

fn optional_address(value: &Value, key: &str) -> Option<u64> {
    value.get(key).and_then(Value::as_str).map(address)
}

fn addresses(value: &Value, key: &str) -> Vec<u64> {
    value
        .get(key)
        .and_then(Value::as_sequence)
        .unwrap_or_else(|| panic!("seed key {key}"))
        .iter()
        .map(|a| address(a.as_str().expect("an address")))
        .collect()
}

/// One message type of the seed.
struct SeedType {
    id: u32,
    entry: Value,
    /// (field number, exe kind)
    fields: Vec<(u32, String)>,
}

fn seed_types() -> Vec<SeedType> {
    let seed = seed_file("messages.json");
    assert_eq!(text(&seed, "build"), BUILD);
    let messages = seed
        .get("messages")
        .and_then(Value::as_mapping)
        .expect("messages");
    messages
        .iter()
        .map(|(id, entry)| {
            let id = trove_schema::parse_type_id(id.as_str().expect("id")).expect("a type id");
            let fields = entry
                .get("fields")
                .and_then(Value::as_sequence)
                .expect("fields")
                .iter()
                .map(|f| {
                    let num = f.get("num").and_then(Value::as_u64).expect("num");
                    (
                        u32::try_from(num).expect("field number"),
                        text(f, "kind").to_owned(),
                    )
                })
                .collect();
            SeedType {
                id,
                entry: entry.clone(),
                fields,
            }
        })
        .collect()
}

/// The one type with id `id`, top-level or inner.
fn type_with_id(set: &SchemaSet, id: u32) -> &TypeDef {
    let found: Vec<&TypeDef> = set
        .types()
        .chain(set.inner_types())
        .filter(|t| t.id == id)
        .collect();
    assert_eq!(found.len(), 1, "0x{id:08X}");
    found[0]
}

/// Whether `kind` reads the exe kind `exe` (Int32 and Int64 an `int`, Float `f32`, Double `f64`, Byte
/// `byte`, Bool `bool`, String `string`, Vector<Byte> `bytes`, `blob` or `envelope_payload`, Result
/// `result`, Class `struct`, Vector<X> a `list` of X). `Result?` is the Result writer without a
/// descriptor.
fn fits(kind: &FieldKind, exe: &str) -> bool {
    match (exe, kind) {
        ("Int32" | "Int64", FieldKind::Int { .. })
        | ("Float", FieldKind::F32)
        | ("Double", FieldKind::F64)
        | ("Byte", FieldKind::Byte)
        | ("Bool", FieldKind::Bool)
        | ("String", FieldKind::String)
        | (
            "Vector<Byte>",
            FieldKind::Bytes | FieldKind::Blob { .. } | FieldKind::EnvelopePayload,
        )
        | ("Result" | "Result?", FieldKind::Result)
        | ("Class", FieldKind::Struct { .. }) => true,
        (vector, FieldKind::List { items }) => vector
            .strip_prefix("Vector<")
            .and_then(|rest| rest.strip_suffix('>'))
            .is_some_and(|element| element != "Byte" && fits(items, element)),
        _ => false,
    }
}

fn field<'a>(set: &'a SchemaSet, message: &str, num: u32) -> &'a FieldDef {
    set.message(message)
        .and_then(|m| m.field(num))
        .unwrap_or_else(|| panic!("{message} field {num}"))
}

fn int(ty: IntType) -> FieldKind {
    FieldKind::Int {
        ty,
        enum_name: None,
    }
}

fn structure(message: Option<&str>) -> FieldKind {
    FieldKind::Struct {
        message: message.map(str::to_owned),
    }
}

fn list(items: FieldKind) -> FieldKind {
    FieldKind::List {
        items: Box::new(items),
    }
}

#[test]
fn set_loads_with_every_registered_type() {
    let catalog = catalog();
    let set = set(&catalog);
    assert_eq!(set.types().count(), 411);
    assert_eq!(set.inner_types().count(), 18);
    let ids: BTreeSet<u32> = set.types().chain(set.inner_types()).map(|t| t.id).collect();
    assert_eq!(ids.len(), 429);
    // One message per type, and no nested message without an id.
    assert_eq!(set.messages().count(), 429);
    assert!(
        set.messages()
            .all(|m| !matches!(m.role, MessageRole::Struct))
    );
    assert_eq!(set.name(), SET);
}

/// Every type id of the seed names exactly one type, whose `provenance.exe` holds the seed's addresses.
#[test]
fn every_seed_type_is_present_once() {
    let catalog = catalog();
    let set = set(&catalog);
    let seed = seed_types();
    assert_eq!(seed.len(), 429);
    for st in &seed {
        let t = type_with_id(set, st.id);
        assert!(set.message(&t.name).is_some(), "{}", t.name);
        let exe = t.provenance.exe.as_ref().expect("provenance.exe");
        assert_eq!(exe.ctor, optional_address(&st.entry, "ctor"), "{}", t.name);
        assert_eq!(
            exe.vtable,
            optional_address(&st.entry, "vtable"),
            "{}",
            t.name
        );
        assert_eq!(
            exe.struct_vtable,
            optional_address(&st.entry, "struct_vtable"),
            "{}",
            t.name
        );
        assert_eq!(
            exe.schema_builder,
            optional_address(&st.entry, "schema_builder"),
            "{}",
            t.name
        );
        assert_eq!(exe.handlers, addresses(&st.entry, "handlers"), "{}", t.name);
        assert_eq!(exe.builders, addresses(&st.entry, "builders"), "{}", t.name);
    }
}

/// Every field of the seed is in its type's message with a kind that reads the exe's kind, but one:
/// SD_ATLAS_JOIN 9, a String in the exe, keeps p1-103-455's bytes, since the one value S1 shows is not
/// UTF-8, which a typed string refuses (OBSERVED; docs/refactor.md, finding of step 1.5).
#[test]
fn every_seed_field_has_the_exe_kind() {
    let catalog = catalog();
    let set = set(&catalog);
    let mut checked = 0;
    let mut kept_bytes = 0;
    for st in seed_types() {
        let name = &type_with_id(set, st.id).name;
        let msg = set.message(name).expect("message");
        for (num, exe) in &st.fields {
            let fd = msg
                .field(*num)
                .unwrap_or_else(|| panic!("{name} lacks field {num} ({exe})"));
            // p1-103-455 reads the overrides' block-entity updates as a list of any (encoding.md section
            // 2.1 names their type INFERRED only); a list still reads a Vector.
            let kept_any = (name.as_str(), *num) == ("MAPDATA_CHUNK_OVERRIDES", 4)
                && fd.kind == list(FieldKind::Any);
            if (name.as_str(), *num, exe.as_str(), &fd.kind)
                == ("SD_ATLAS_JOIN", 9, "String", &FieldKind::Bytes)
            {
                kept_bytes += 1;
            } else {
                assert!(
                    fits(&fd.kind, exe) || kept_any,
                    "{name} field {num}: {:?}, the exe {exe}",
                    fd.kind
                );
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 1487);
    assert_eq!(kept_bytes, 1, "SD_ATLAS_JOIN 9 is bytes, the one exception");
}

/// The types p1-103-455 does not name: 40 names proposed from the client's code, the others `EXE_` and
/// their id, every field `unknown_<n>` and optional, the direction from the client's code, the
/// connection unknown and the exe hit counts of the 103-457 exe.
#[test]
fn the_types_p1_103_455_does_not_name() {
    let catalog = catalog();
    let set = set(&catalog);
    let base = base(&catalog);
    // Their exe hit counts are the 103-457 ones, which the 103-457 profile listed until the profile
    // switch (step 1.6): the 103-455 profile's, but for the three its registry note names.
    let registry = catalog
        .profile("STABLE-103-455-A-339046")
        .and_then(|p| p.exe_registry.as_ref())
        .expect("the 103-455 profile's exe registry");
    let recounted = BTreeMap::from([(0x0023_4EE2, 3), (0x0083_A32F, 3), (0x008C_7CE0, 2)]);
    let (mut proposed, mut exe_named) = (0, 0);
    for st in seed_types() {
        if base
            .types()
            .chain(base.inner_types())
            .any(|t| t.id == st.id)
        {
            continue;
        }
        let t = type_with_id(set, st.id);
        assert_eq!(t.scope, TypeScope::TopLevel, "{}", t.name);
        if t.name.starts_with("EXE_") {
            assert_eq!(t.name, format!("EXE_{:08X}", st.id));
            exe_named += 1;
        } else {
            assert!(
                t.notes
                    .starts_with("Name proposed from the client's code (INFERRED"),
                "{}: {}",
                t.name,
                t.notes
            );
            proposed += 1;
        }
        let direction = match text(&st.entry, "direction") {
            "receives" => Direction::S2c,
            "builds" => Direction::C2s,
            "both" => Direction::Both,
            "neither" => Direction::Unknown,
            other => panic!("direction {other}"),
        };
        assert_eq!(t.direction, direction, "{}", t.name);
        assert_eq!(t.connection, Connection::Unknown, "{}", t.name);
        assert!(t.also_on.is_empty(), "{}", t.name);
        assert_eq!(
            t.provenance.exe_hits,
            recounted
                .get(&st.id)
                .or_else(|| registry.unnamed.get(&st.id))
                .copied(),
            "{}",
            t.name
        );
        assert!(t.provenance.verified_on.is_empty(), "{}", t.name);
        assert!(
            t.provenance.source.contains(BUILD) && t.provenance.source.contains("FACT"),
            "{}",
            t.name
        );
        let msg = set.message(&t.name).expect("message");
        assert_eq!(
            msg.fields.iter().map(|f| f.num).collect::<Vec<_>>(),
            st.fields.iter().map(|(num, _)| *num).collect::<Vec<_>>(),
            "{}",
            t.name
        );
        for fd in &msg.fields {
            assert_eq!(fd.name, format!("unknown_{}", fd.num), "{}", t.name);
            assert!(fd.optional, "{}.{}", t.name, fd.name);
            assert!(fd.const_value.is_none() && fd.default.is_none());
        }
        assert_eq!(
            msg.unknown_fields_sensitive,
            Sensitivity::None,
            "{}",
            t.name
        );
        assert!(msg.examples.is_empty(), "{}", t.name);
    }
    assert_eq!((proposed, exe_named), (40, 319));
}

/// The marks of the types p1-103-455 does not name follow the policy the owner approved
/// (docs/refactor.md, decision 7): text, raw bytes and results personal, everything else none, except
/// the column bytes of WORLD_ZONE_STATE's elements.
#[test]
fn the_new_types_are_marked_by_the_policy() {
    let catalog = catalog();
    let set = set(&catalog);
    let base = base(&catalog);
    let mut counts: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for t in set.types().filter(|t| base.type_by_name(&t.name).is_none()) {
        for fd in &set.message(&t.name).expect("message").fields {
            let kind = match &fd.kind {
                FieldKind::List { items } => match **items {
                    FieldKind::String => "list of string",
                    FieldKind::Int { .. } => "list of int",
                    FieldKind::Struct { .. } => "list of struct",
                    _ => panic!("{}.{}: {:?}", t.name, fd.name, fd.kind),
                },
                other => other.name(),
            };
            let column_bytes = t.id == 0x0A39_720B && fd.num == 1;
            let expected = match kind {
                "string" | "list of string" | "result" => Sensitivity::Personal,
                "bytes" if !column_bytes => Sensitivity::Personal,
                _ => Sensitivity::None,
            };
            assert_eq!(fd.sensitive, expected, "{}.{}", t.name, fd.name);
            *counts.entry((kind, fd.sensitive.as_str())).or_default() += 1;
        }
    }
    let personal: usize = counts
        .iter()
        .filter(|((_, s), _)| *s == "personal")
        .map(|(_, n)| n)
        .sum();
    assert_eq!(counts.values().sum::<usize>(), 1228);
    assert_eq!(personal, 306);
    for (kind, n) in [
        ("string", 268),
        ("list of string", 16),
        ("result", 14),
        ("bytes", 8),
    ] {
        assert_eq!(counts.get(&(kind, "personal")), Some(&n), "{kind}");
    }
    assert_eq!(counts.get(&("bytes", "none")), Some(&1));
}

/// No `EXE_` name collides with another name, in the set or in the code generated from it: every
/// `EXE_` name is its own id, p1-103-455 and the proposals use none, and no two message names give one
/// Rust type name (which ignores case and underscores).
#[test]
fn no_exe_name_collides() {
    let catalog = catalog();
    let set = set(&catalog);
    let base = base(&catalog);
    for t in set.types().chain(set.inner_types()) {
        if let Some(hex) = t.name.strip_prefix("EXE_") {
            assert_eq!(hex, format!("{:08X}", t.id), "{}", t.name);
            assert!(base.type_by_name(&t.name).is_none(), "{}", t.name);
        }
    }
    assert!(
        base.messages().all(|m| !m.name.starts_with("EXE_")),
        "p1-103-455 uses no EXE_ name"
    );
    let mut rust_names: BTreeMap<String, &str> = BTreeMap::new();
    for msg in set.messages() {
        let folded: String = msg
            .name
            .chars()
            .filter(|c| *c != '_')
            .map(|c| c.to_ascii_lowercase())
            .collect();
        if let Some(other) = rust_names.insert(folded, &msg.name) {
            panic!("{other} and {} give one Rust name", msg.name);
        }
    }
    assert_eq!(rust_names.len(), 429);
}

/// The kinds of schema-proposal.md Part B that step 1.4 decides.
#[test]
fn part_b_kinds() {
    let catalog = catalog();
    let set = set(&catalog);
    for (message, num, kind, sensitive) in [
        ("SD_ATLAS_JOIN", 6, FieldKind::F32, Sensitivity::None),
        // AUTH_RESP2's fields it does not name are secret, so the added one is too.
        ("AUTH_RESP2", 0, FieldKind::Result, Sensitivity::Secret),
        ("WORLD_DATA", 2, FieldKind::Result, Sensitivity::None),
        (
            "WORLD_LOCAL_PLAYER_LOADED",
            3,
            FieldKind::Result,
            Sensitivity::None,
        ),
        // The client's builder leaves it empty (FACT); the rest of the message is secret.
        ("SD_LOGIN_FOLLOWUP", 3, structure(None), Sensitivity::Secret),
    ] {
        let fd = field(set, message, num);
        assert_eq!(
            (&fd.kind, fd.sensitive),
            (&kind, sensitive),
            "{message} {num}"
        );
        assert_eq!(fd.name, format!("unknown_{num}"));
        assert!(fd.optional);
    }
}

/// SD_ATLAS_JOIN, the request to change world, has the exe's nineteen fields: p1-103-455's five and
/// fourteen added, the Int64 ids among them secret (the Part B questions at their defaults), and field
/// 9 bytes as in p1-103-455 (`one_kind_keeps_p1_103_455s_bytes`).
#[test]
fn sd_atlas_join_fields() {
    let catalog = catalog();
    let set = set(&catalog);
    let atlas = set.message("SD_ATLAS_JOIN").expect("SD_ATLAS_JOIN");
    assert_eq!(
        atlas.fields.iter().map(|f| f.num).collect::<Vec<_>>(),
        (0..=18).collect::<Vec<_>>()
    );
    let kinds: Vec<FieldKind> = atlas.fields.iter().map(|f| f.kind.clone()).collect();
    assert_eq!(
        kinds,
        [
            int(IntType::I32),
            int(IntType::U64),
            int(IntType::I64),
            int(IntType::I32),
            int(IntType::I32),
            FieldKind::String,
            FieldKind::F32,
            int(IntType::I64),
            int(IntType::I32),
            FieldKind::Bytes,
            FieldKind::Bool,
            int(IntType::I32),
            int(IntType::I32),
            int(IntType::I32),
            int(IntType::I32),
            FieldKind::Bool,
            FieldKind::Bool,
            int(IntType::I32),
            int(IntType::I32),
        ]
    );
    let marked: Vec<(u32, Sensitivity)> = atlas
        .fields
        .iter()
        .filter(|f| f.sensitive != Sensitivity::None)
        .map(|f| (f.num, f.sensitive))
        .collect();
    assert_eq!(
        marked,
        [
            (1, Sensitivity::AccountId),
            (2, Sensitivity::Secret),
            (5, Sensitivity::Personal),
            (7, Sensitivity::Secret),
        ]
    );
    assert_eq!(
        set.type_by_name("SD_ATLAS_JOIN").map(|t| t.scope),
        Some(TypeScope::Inner)
    );
}

/// Where p1-103-455 reads a field otherwise than the exe, the set takes the exe's kind and keeps the
/// mark: the six tightenings of schema-proposal.md Part A, two of the three fields the 1.3 export
/// found (the third is `one_kind_keeps_p1_103_455s_bytes`), and the integer widths of
/// WORLD_LEADERBOARD_ENTRIES 0 to 4, so that its 64-bit request and board ids read.
#[test]
fn kinds_follow_the_exe() {
    let catalog = catalog();
    let set = set(&catalog);
    let base = base(&catalog);
    for (message, num, kind) in [
        ("AUTH_HANDSHAKE_ACK", 0, FieldKind::Bool),
        ("WORLD_HANDSHAKE_ACK", 0, FieldKind::Bool),
        ("WORLD_ENTITY_UPDATE", 0, int(IntType::I64)),
        ("NM_LOGIN_QUEUE", 0, int(IntType::I32)),
        ("SD_LOGIN_FOLLOWUP", 4, int(IntType::I32)),
        ("SOCIAL_ENTRY", 7, int(IntType::I32)),
        ("WORLD_LOGIN_FINISHED", 0, FieldKind::Result),
        ("WORLD_XC_CHALLENGE", 1, FieldKind::Bytes),
        ("WORLD_LEADERBOARD_ENTRIES", 0, int(IntType::I32)),
        ("WORLD_LEADERBOARD_ENTRIES", 1, int(IntType::I64)),
        ("WORLD_LEADERBOARD_ENTRIES", 2, int(IntType::I64)),
        ("WORLD_LEADERBOARD_ENTRIES", 3, int(IntType::I64)),
        ("WORLD_LEADERBOARD_ENTRIES", 4, int(IntType::I32)),
    ] {
        let (ours, theirs) = (field(set, message, num), field(base, message, num));
        assert_eq!(ours.kind, kind, "{message} {num}");
        assert_ne!(theirs.kind, kind, "{message} {num}");
        assert_eq!(
            (&ours.name, ours.sensitive, ours.optional),
            (&theirs.name, theirs.sensitive, theirs.optional),
            "{message} {num}"
        );
    }
    for (message, num) in [("WORLD_LOGIN_FINISHED", 0), ("WORLD_XC_CHALLENGE", 1)] {
        let (ours, theirs) = (field(set, message, num), field(base, message, num));
        assert!(
            ours.notes.starts_with(&theirs.notes)
                && ours
                    .notes
                    .contains("protocol/seeds/exe-103-457/messages.json"),
            "{message} {num}: {}",
            ours.notes
        );
    }
}

/// SD_ATLAS_JOIN 9 is a String in the exe, but the one value S1 shows is 4 bytes that are not UTF-8
/// (OBSERVED, counts only; docs/refactor.md, finding of step 1.5), which a typed string refuses. So
/// the set keeps p1-103-455's bytes, and the client's world-change request always decodes; its notes
/// cite the exe's kind and the observation, and its name and mark are p1-103-455's.
#[test]
fn one_kind_keeps_p1_103_455s_bytes() {
    let catalog = catalog();
    let set = set(&catalog);
    let base = base(&catalog);
    let seed = seed_types();
    let atlas = seed
        .iter()
        .find(|t| t.id == 0x0354_E120)
        .expect("SD_ATLAS_JOIN in the seed");
    assert!(atlas.fields.contains(&(9, "String".to_owned())));
    let (ours, theirs) = (
        field(set, "SD_ATLAS_JOIN", 9),
        field(base, "SD_ATLAS_JOIN", 9),
    );
    assert_eq!(
        (&ours.kind, &theirs.kind),
        (&FieldKind::Bytes, &FieldKind::Bytes)
    );
    assert_eq!(
        (&ours.name, ours.sensitive, ours.optional),
        (&theirs.name, theirs.sensitive, theirs.optional)
    );
    assert!(
        ours.notes.starts_with(&theirs.notes)
            && ours
                .notes
                .contains("String in the 103-457 exe's descriptors")
            && ours.notes.contains("not UTF-8 (OBSERVED"),
        "{}",
        ours.notes
    );
}

/// The fields added to the types p1-103-455 names: 75 in all, of which 25 carry a mark (13 personal, 12
/// secret, the Part B questions at their defaults), the rest none.
#[test]
fn marks_of_the_fields_added_to_named_types() {
    let catalog = catalog();
    let set = set(&catalog);
    let base = base(&catalog);
    let mut added = 0;
    let mut marked = BTreeSet::new();
    for theirs in base.messages() {
        let ours = set.message(&theirs.name).expect("message kept");
        for fd in ours.fields.iter().filter(|f| theirs.field(f.num).is_none()) {
            added += 1;
            assert_eq!(fd.name, format!("unknown_{}", fd.num), "{}", ours.name);
            assert!(fd.optional, "{}.{}", ours.name, fd.name);
            if fd.sensitive != Sensitivity::None {
                marked.insert((ours.name.as_str(), fd.num, fd.sensitive.as_str()));
            }
        }
    }
    assert_eq!(added, 75);
    let (personal, secret) = ("personal", "secret");
    let expected = BTreeSet::from([
        ("AUTH_RESP2", 0, secret),
        ("CHAT_MESSAGE", 2, secret),
        ("CHAT_MESSAGE", 3, personal),
        ("CHAT_MESSAGE", 5, personal),
        ("CHAT_MESSAGE", 6, secret),
        ("CHAT_MESSAGE", 8, personal),
        ("CHAT_MESSAGE", 11, personal),
        ("NET_KEEPALIVE", 0, secret),
        ("NET_KEEPALIVE", 1, personal),
        ("NM_ACK", 0, personal),
        ("NM_RECV_LOGIN", 1, personal),
        ("NM_USERNAME", 2, secret),
        ("NM_USERNAME", 3, secret),
        ("NM_USERNAME", 4, secret),
        ("SD_ATLAS_JOIN", 2, secret),
        ("SD_ATLAS_JOIN", 5, personal),
        ("SD_ATLAS_JOIN", 7, secret),
        ("SD_JOIN_WORLD", 1, secret),
        ("SD_LOGIN_FOLLOWUP", 3, secret),
        ("SD_LOGIN_FOLLOWUP", 5, personal),
        ("SD_LOGIN_FOLLOWUP", 6, personal),
        ("SOCIAL_ENTRY", 2, personal),
        ("SOCIAL_ENTRY", 3, secret),
        ("SOCIAL_ENTRY", 5, personal),
        ("WORLD_004DBA16", 2, personal),
    ]);
    assert_eq!(marked, expected);
    assert_eq!(marked.iter().filter(|(_, _, s)| *s == personal).count(), 13);
    // CHAT_MESSAGE 11, a list of strings, is personal: it could hold names.
    assert_eq!(field(set, "CHAT_MESSAGE", 11).kind, list(FieldKind::String));
}

/// A struct field names its type only where docs/research/protocol-map/encoding.md section 2.1 gives it
/// as FACT or OBSERVED, plus p1-103-455's social list (INFERRED there from the names, and kept).
#[test]
fn struct_fields_name_their_type_only_where_known() {
    let catalog = catalog();
    let set = set(&catalog);
    let mut named = BTreeSet::new();
    for msg in set.messages() {
        for fd in &msg.fields {
            for kind in fd.kind.with_items() {
                if let FieldKind::Struct {
                    message: Some(inner),
                } = kind
                {
                    named.insert((msg.name.as_str(), fd.num, inner.as_str()));
                }
            }
        }
    }
    assert_eq!(
        named,
        BTreeSet::from([
            ("MAPDATA_BLOCK_CHANGE", 3, "MAPDATA_CHUNK_OVERRIDES"),
            ("MAPDATA_COLUMN_MANIFEST", 0, "MAPDATA_COLUMN_REF"),
            ("NM_SOCIAL_LIST", 0, "SOCIAL_ENTRY"),
            ("SD_SEND_CHAT", 0, "CHAT_MESSAGE"),
            ("WORLD_004DBA16", 1, "EXE_008C7CE0"),
            ("WORLD_MAP_DATA", 3, "MAPDATA_CHUNK_OVERRIDES"),
        ])
    );
}

/// The two layouts p1-103-455 left empty, now declared as the exe reads them: WORLD_004DBA16 with its
/// bytes personal, and WORLD_ZONE_STATE, whose elements' column bytes are geometry (none).
#[test]
fn the_layouts_p1_103_455_left_empty() {
    let catalog = catalog();
    let set = set(&catalog);
    let base = base(&catalog);
    let dba16 = set.message("WORLD_004DBA16").expect("WORLD_004DBA16");
    let kinds: Vec<(u32, &FieldKind, Sensitivity)> = dba16
        .fields
        .iter()
        .map(|f| (f.num, &f.kind, f.sensitive))
        .collect();
    assert_eq!(
        kinds,
        [
            (0, &int(IntType::I64), Sensitivity::None),
            (1, &structure(Some("EXE_008C7CE0")), Sensitivity::None),
            (2, &FieldKind::Bytes, Sensitivity::Personal),
        ]
    );
    let zone = set.message("WORLD_ZONE_STATE").expect("WORLD_ZONE_STATE");
    assert_eq!(zone.fields.len(), 1);
    assert_eq!(zone.fields[0].kind, list(structure(None)));
    assert_eq!(zone.fields[0].sensitive, Sensitivity::None);
    let element = set.embedded_message(0x0A39_720B).expect("0x0A39720B");
    assert_eq!(element.field(0).map(|f| &f.kind), Some(&structure(None)));
    let bytes = element.field(1).expect("field 1");
    assert_eq!(
        (&bytes.kind, bytes.sensitive),
        (&FieldKind::Bytes, Sensitivity::None)
    );
    for name in ["WORLD_004DBA16", "WORLD_ZONE_STATE"] {
        let ours = set.message(name).expect(name);
        let theirs = base.message(name).expect(name);
        assert!(theirs.fields.is_empty(), "{name}");
        assert_eq!(
            ours.unknown_fields_sensitive,
            Sensitivity::Personal,
            "{name}: undeclared fields stay personal"
        );
        assert!(ours.notes.starts_with(&theirs.notes), "{name}");
    }
}

/// Every entry of p1-103-455 is kept: its types (provenance.exe added), its messages' fields (bar the
/// eight kinds the exe corrects, and the notes of SD_ATLAS_JOIN 9, whose kind stays), examples,
/// envelopes, marks, notes and citations.
#[test]
fn p1_103_455_is_kept() {
    let catalog = catalog();
    let set = set(&catalog);
    let base = base(&catalog);
    for theirs in base.types().chain(base.inner_types()) {
        let ours = set.type_by_name(&theirs.name).expect("type kept");
        let mut expected = theirs.clone();
        assert!(expected.provenance.exe.is_none());
        expected.provenance.exe.clone_from(&ours.provenance.exe);
        assert!(expected.provenance.exe.is_some(), "{}", theirs.name);
        assert_eq!(ours, &expected);
    }
    let corrected = BTreeSet::from([
        ("AUTH_HANDSHAKE_ACK", 0),
        ("WORLD_HANDSHAKE_ACK", 0),
        ("WORLD_ENTITY_UPDATE", 0),
        ("NM_LOGIN_QUEUE", 0),
        ("SD_LOGIN_FOLLOWUP", 4),
        ("SOCIAL_ENTRY", 7),
        ("WORLD_LOGIN_FINISHED", 0),
        ("SD_ATLAS_JOIN", 9),
        ("WORLD_XC_CHALLENGE", 1),
        ("WORLD_LEADERBOARD_ENTRIES", 0),
        ("WORLD_LEADERBOARD_ENTRIES", 1),
        ("WORLD_LEADERBOARD_ENTRIES", 2),
        ("WORLD_LEADERBOARD_ENTRIES", 3),
        ("WORLD_LEADERBOARD_ENTRIES", 4),
    ]);
    let mut examples = 0;
    for theirs in base.messages() {
        let ours = set.message(&theirs.name).expect("message kept");
        for fd in &theirs.fields {
            let mine = ours.field(fd.num).expect("field kept");
            if corrected.contains(&(theirs.name.as_str(), fd.num)) {
                let mine = FieldDef {
                    kind: fd.kind.clone(),
                    notes: fd.notes.clone(),
                    ..mine.clone()
                };
                assert_eq!(&mine, fd, "{} {}", theirs.name, fd.num);
            } else {
                assert_eq!(mine, fd, "{} {}", theirs.name, fd.num);
            }
        }
        let held = ["WORLD_004DBA16", "WORLD_ZONE_STATE"].contains(&theirs.name.as_str());
        let comparable = |m: &MessageDef| MessageDef {
            fields: Vec::new(),
            examples: Vec::new(),
            notes: if held { String::new() } else { m.notes.clone() },
            file: PathBuf::new(),
            ..m.clone()
        };
        assert_eq!(comparable(ours), comparable(theirs), "{}", theirs.name);
        assert_eq!(
            ours.examples.len(),
            theirs.examples.len(),
            "{}",
            theirs.name
        );
        for (mine, example) in ours.examples.iter().zip(&theirs.examples) {
            assert_eq!(mine.bytes, example.bytes, "{}", theirs.name);
            if theirs.name != "WORLD_004DBA16" {
                assert_eq!(mine, example, "{}", theirs.name);
            }
            examples += 1;
        }
    }
    assert_eq!(examples, 45);
    // The fake WORLD_004DBA16 example puts field 0 on wire 5, which the exe's Int64 does not allow.
    let example = &set.message("WORLD_004DBA16").expect("message").examples[0];
    assert!(!example.clean);
}

/// The enum of net-event parameter kinds gains color4 (10) and matrix (12) and keeps the rest.
#[test]
fn parameter_kinds() {
    let catalog = catalog();
    let set = set(&catalog);
    let base = base(&catalog);
    let ours = set.enum_def("net_event_param_kind").expect("enum");
    let theirs = base.enum_def("net_event_param_kind").expect("enum");
    assert_eq!(ours.name_of(10), Some("color4"));
    assert_eq!(ours.name_of(12), Some("matrix"));
    assert_eq!(theirs.name_of(10), None);
    assert_eq!(theirs.name_of(12), None);
    for value in &theirs.values {
        assert_eq!(ours.name_of(value.value), Some(value.name.as_str()));
    }
    assert_eq!(ours.values.len(), theirs.values.len() + 2);
}

/// The kind words of the net-event seed in `netevents.yaml`'s vocabulary.
fn param_word(word: &str) -> &'static str {
    match word {
        "int" => "int",
        "uint" => "uint",
        "uint?" => "uint_or_bool",
        "bool" => "bool",
        "int64" => "int64",
        "string" => "string",
        "float" => "float",
        "double" => "double",
        "vec3f" => "vec3f",
        "vec3i" => "vec3i",
        "quaternion" => "quaternion",
        "color4" => "color4",
        "floatlist" | "kind12" => "matrix",
        "result (no kind)" => "result",
        "list<int>" => "list[int]",
        "list<string>" => "list[string]",
        "list<int64>" => "list[int64]",
        "list<(int, string)>" => "list[int,string]",
        "list<(int, int64)>" => "list[int,int64]",
        other => panic!("seed parameter kind {other}"),
    }
}

/// The distinct parameter lists of one side of a seed event, in the set's words.
fn seed_lists(event: &Value, side: &str) -> BTreeSet<Vec<&'static str>> {
    event
        .get(side)
        .and_then(Value::as_sequence)
        .expect("side")
        .iter()
        .map(|e| {
            e.get("params")
                .and_then(Value::as_sequence)
                .expect("params")
                .iter()
                .map(|p| param_word(p.as_str().expect("word")))
                .collect()
        })
        .collect()
}

/// `netevents.yaml` holds every name of the net-event seed, 437 (the unnamed senders give no name),
/// `OnFloorSetCompleted` and `OnCompletedBadge`, which the seed lacks (OBSERVED from the server, the
/// 103-463 capture and the goldens), with
/// the parameter lists of its handlers and senders; `component` where one component handles the event
/// (its wire id halved, the registry index) or, for an event the client only sends, where the S7
/// catalogue shows field 4 (OBSERVED); the owners of the others in the notes. Three have the exe's
/// own read (`spikes/protomap/export_schema.py`): `DetachPart` two strings where the seed has one and
/// no handler, `SetPositionTarget` two vec3f where the seed has one, and `OnDeconstructFailed` an int
/// and two bools where the seed's handler has none; the four leaderboard requests are sent on 0x2D4
/// (362) as their senders write them.
#[test]
fn net_events() {
    let catalog = catalog();
    let set = set(&catalog);
    let seed = seed_file("netevents.json");
    let events = seed
        .get("events")
        .and_then(Value::as_mapping)
        .expect("events");
    assert_eq!(events.len(), 437);
    assert_eq!(set.net_events().count(), 439);
    let clear = set.net_event("OnFloorSetCompleted").expect("by hand");
    let badge = set.net_event("OnCompletedBadge").expect("by hand");
    {
        use trove_schema::ParamKind::{Float, Int, ListInt, String};
        let read = vec![vec![Int, Int, Float, ListInt]];
        assert_eq!((clear.component, &clear.params_handled), (Some(313), &read));
        assert!(clear.params_sent.is_empty() && clear.notes.contains("OBSERVED"));
        let read = vec![vec![String, Int]];
        assert_eq!((badge.component, &badge.params_handled), (Some(297), &read));
        assert!(badge.params_sent.is_empty() && badge.notes.contains("OBSERVED"));
    }
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut from_s7 = BTreeMap::new();
    for (name, event) in events {
        let name = name.as_str().expect("name");
        let def = set
            .net_event(name)
            .unwrap_or_else(|| panic!("{name} missing"));
        let sent_by_hand = {
            use trove_schema::ParamKind::{Int, Int64, ListInt64};
            match name {
                "GetLeaderboardInternal" => Some(vec![Int64, Int, Int, Int64]),
                "GetLeaderboardRadiusInternal" => Some(vec![Int64, Int, Int64]),
                "GetLeaderboardFriendsInternal" => Some(vec![Int64, ListInt64, Int64]),
                "GetLeaderboardRadiusFriendsInternal" => Some(vec![Int64, Int, ListInt64, Int64]),
                _ => None,
            }
        };
        if let Some(sent) = sent_by_hand {
            assert_eq!((def.component, &def.params_sent), (Some(362), &vec![sent]));
            assert!(def.params_handled.is_empty() && def.notes.contains("by hand"));
            continue;
        }
        let by_hand = match name {
            "DetachPart" => Some((217, trove_schema::ParamKind::String)),
            "SetPositionTarget" => Some((60, trove_schema::ParamKind::Vec3f)),
            _ => None,
        };
        if let Some((component, kind)) = by_hand {
            let two = vec![vec![kind; 2]];
            assert_eq!(
                (def.component, &def.params_handled),
                (Some(component), &two),
                "{name}"
            );
            assert!(
                def.params_sent == two && def.notes.contains("by hand"),
                "{name}"
            );
            continue;
        }
        let read_by_hand = {
            use trove_schema::ParamKind::{Int, ListInt, ListString, String, UintOrBool};
            match name {
                "OnDeconstructFailed" => Some((266, vec![Int, UintOrBool, UintOrBool])),
                "ClaimFailed" => Some((372, vec![String, Int])),
                "ClaimAllCompleted" => Some((372, vec![ListString, ListString, ListInt])),
                _ => None,
            }
        };
        if let Some((component, read)) = read_by_hand {
            assert_eq!(
                (def.component, &def.params_handled),
                (Some(component), &vec![read])
            );
            assert!(def.params_sent.is_empty() && def.notes.contains("by hand"));
            continue;
        }
        let words = |lists: &[Vec<trove_schema::ParamKind>]| -> BTreeSet<Vec<&'static str>> {
            lists
                .iter()
                .map(|l| l.iter().map(|k| k.as_str()).collect())
                .collect()
        };
        assert_eq!(
            words(&def.params_handled),
            seed_lists(event, "handlers"),
            "{name}"
        );
        assert_eq!(
            words(&def.params_sent),
            seed_lists(event, "senders"),
            "{name}"
        );
        let handlers = event
            .get("handlers")
            .and_then(Value::as_sequence)
            .expect("handlers");
        let owners: BTreeSet<u64> = handlers
            .iter()
            .flat_map(|h| {
                h.get("owners")
                    .and_then(Value::as_sequence)
                    .expect("owners")
            })
            .map(|o| address(text(o, "component")))
            .collect();
        let kind = if handlers.is_empty() {
            match def.component {
                Some(component) => {
                    assert!(def.notes.contains("S7 catalogue"), "{name}");
                    from_s7.insert(name, component);
                    "sent only, component from S7"
                }
                None => "sent only, no component",
            }
        } else if owners.len() == 1 {
            let wire = owners.first().copied().expect("one owner");
            assert_eq!(def.component.map(u64::from), Some(wire / 2), "{name}");
            "handled by one component"
        } else {
            assert_eq!(def.component, None, "{name}");
            if owners.is_empty() {
                "handled, no component"
            } else {
                for wire in &owners {
                    assert!(def.notes.contains(&format!("0x{wire:x}")), "{name}");
                }
                "handled by several components"
            }
        };
        *counts.entry(kind).or_default() += 1;
    }
    assert_eq!(
        counts,
        BTreeMap::from([
            ("handled by one component", 260),
            ("handled by several components", 27),
            ("handled, no component", 31),
            ("sent only, component from S7", 10),
            ("sent only, no component", 100),
        ])
    );
    assert_eq!(
        from_s7,
        BTreeMap::from([
            ("ClearStoredItem", 147),
            ("ClientSeenAll", 372),
            ("Deconstruct", 266),
            ("GetListingsInternal", 328),
            ("GiveTo", 121),
            ("MovementUpdate", 28),
            ("SetDefaultSearchFilters", 328),
            ("SetInput", 18),
            ("SetUIShownSlots", 8),
            ("Upgrade", 436),
        ])
    );
    // The names only S7 shows are not in the exe's record.
    for name in ["Equip", "LogFps", "Loot", "Ping"] {
        assert!(set.net_event(name).is_none(), "{name}");
    }
    // troved's own field-4 literals (crates/troved/src/world/net_event.rs): where the set gives a
    // component it is troved's, the value S7 showed on the wire; the one event the exe does not
    // handle keeps its literal (docs/refactor.md steps 1.7 and 1.9).
    let component = |name: &str| set.net_event(name).expect(name).component;
    for (name, literal) in [
        ("FinishPing", 84),
        ("ReceiveWorldTimeSynchronization", 359),
        ("SetInput", 18),
        ("EnableWingsMovement", 294),
        ("DisableWingsMovement", 294),
        ("HideEquipmentSlot", 66),
        ("SetClass", 10),
        ("SetRotationLocal", 23),
        ("SetVelocity", 23),
        ("SetMode", 47),
        ("SetQuickSlot", 47),
        ("SetClientMounted", 81),
    ] {
        assert_eq!(component(name), Some(literal), "{name}");
    }
    assert_eq!(component("CooldownComplete"), None);
}

/// Since the profile switch (step 1.6) the 103-457 profile names exe-103-457, which names every id
/// the exe registers, so the profile's registry lists none unnamed; their hit counts moved into the
/// set (`the_types_p1_103_455_does_not_name`).
#[test]
fn the_457_profile_names_exe_103_457() {
    let catalog = catalog();
    let set = set(&catalog);
    let profile = catalog.profile(BUILD).expect("profile");
    assert_eq!(profile.schema_set, SET);
    let registry = profile.exe_registry.as_ref().expect("registry");
    assert!(registry.unnamed.is_empty());
    let ids: BTreeSet<u32> = set.types().chain(set.inner_types()).map(|t| t.id).collect();
    assert_eq!(usize::try_from(registry.total).ok(), Some(ids.len()));
    let (_, resolved) = catalog.resolve(BUILD).expect("resolve");
    assert_eq!(resolved.name(), SET);
}
