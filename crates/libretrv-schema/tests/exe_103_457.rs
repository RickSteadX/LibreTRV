//! Schema set exe-103-457 against the FACT record it was written from: every type and field of the
//! exe seed with the exe's kind, every net event of it, and the types and kinds it adds to or changes
//! from p1-103-455. The seed, protocol/seeds/exe-103-457/kinds.txt, is cut from messages.json and
//! netevents.json (`git show b002672c:protocol/seeds/exe-103-457/<file>`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use libretrv_schema::{
    Catalog, FieldDef, FieldKind, IntType, MessageRole, SchemaSet, Sensitivity, TypeDef, TypeScope,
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

fn address(text: &str) -> u64 {
    text.strip_prefix("0x")
        .and_then(|hex| u64::from_str_radix(hex, 16).ok())
        .unwrap_or_else(|| panic!("`{text}` is not an address"))
}

/// What this file reads of the exe seed, protocol/seeds/exe-103-457/kinds.txt (its header gives the form).
struct Seed {
    /// Every message type: its id and its fields, (field number, exe kind).
    types: Vec<(u32, Vec<(u32, String)>)>,
    events: Vec<SeedEvent>,
}

/// One net event of the seed, its parameter lists in the set's words.
struct SeedEvent {
    name: String,
    /// The distinct parameter lists of its handlers; `None` where no handler handles it.
    handlers: Option<BTreeSet<Vec<&'static str>>>,
    senders: BTreeSet<Vec<&'static str>>,
    /// The wire ids of its handlers' owner components.
    owners: BTreeSet<u64>,
}

fn seed() -> Seed {
    let path = workspace().join("protocol/seeds/exe-103-457/kinds.txt");
    let text = std::fs::read_to_string(&path).expect("seed readable");
    let lists = |column: &str| -> Option<BTreeSet<Vec<&'static str>>> {
        (column != "-").then(|| {
            column
                .split(" / ")
                .map(|l| match l {
                    "()" => Vec::new(),
                    _ => l.split(';').map(param_word).collect(),
                })
                .collect()
        })
    };
    let (mut seed, mut build) = (
        Seed {
            types: Vec::new(),
            events: Vec::new(),
        },
        None,
    );
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        if let Some(name) = line.strip_prefix("build ") {
            build = Some(name);
        } else if line.starts_with("0x") {
            let mut words = line.split(' ');
            let id = libretrv_schema::parse_type_id(words.next().expect("id")).expect("a type id");
            let fields = words
                .map(|w| {
                    let (num, kind) = w.split_once(':').expect("num:kind");
                    (num.parse().expect("field number"), kind.to_owned())
                })
                .collect();
            seed.types.push((id, fields));
        } else {
            let [name, handlers, senders, owners] = line.split(" | ").collect::<Vec<_>>()[..]
            else {
                panic!("seed line {line}")
            };
            seed.events.push(SeedEvent {
                name: name.to_owned(),
                handlers: lists(handlers),
                senders: lists(senders).unwrap_or_default(),
                owners: match owners {
                    "-" => BTreeSet::new(),
                    _ => owners.split(' ').map(address).collect(),
                },
            });
        }
    }
    assert_eq!(build, Some(BUILD));
    seed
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

/// Every field of the seed is in its type's message with a kind that reads the exe's kind, but one:
/// SD_ATLAS_JOIN 9, a String in the exe, keeps p1-103-455's bytes, since the one value S1 shows is not
/// UTF-8, which a typed string refuses (OBSERVED).
#[test]
fn every_seed_field_has_the_exe_kind() {
    let catalog = catalog();
    let set = set(&catalog);
    let mut checked = 0;
    let mut kept_bytes = 0;
    let seed = seed();
    assert_eq!(seed.types.len(), 429);
    for (id, fields) in &seed.types {
        let name = &type_with_id(set, *id).name;
        let msg = set.message(name).expect("message");
        for (num, exe) in fields {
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

/// The marks of the types p1-103-455 does not name follow one policy: text, raw bytes and results
/// personal, everything else none, except the column bytes of WORLD_ZONE_STATE's elements.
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

/// The kinds of schema-proposal.md Part B that exe-103-457 decides.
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
/// 9 bytes as in p1-103-455 (the one exception of `every_seed_field_has_the_exe_kind`).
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
/// mark: the six tightenings of schema-proposal.md Part A, two of the three fields the exe export
/// found (the third, SD_ATLAS_JOIN 9, keeps p1-103-455's bytes), and the integer widths of
/// WORLD_LEADERBOARD_ENTRIES 0 to 4, so that its 64-bit request and board ids read, and of
/// WORLD_MARKET_LISTINGS 0 and 1, its 64-bit request and account ids.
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
        ("WORLD_MARKET_LISTINGS", 0, int(IntType::I64)),
        ("WORLD_MARKET_LISTINGS", 1, int(IntType::I64)),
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

/// `netevents.yaml` holds every name of the net-event seed, 437 (the unnamed senders give no name),
/// `OnFloorSetCompleted` and `OnCompletedBadge`, which the seed lacks (OBSERVED from the server, the
/// 103-463 capture and the goldens), with the parameter lists of its handlers and senders;
/// `component` where one component handles the event (its wire id halved, the registry index) or,
/// for an event the client only sends, where the S7 catalogue shows field 4 (OBSERVED); the owners
/// of the others in the notes. Three have the exe's own read (the protocol-map pipeline's
/// `export_schema.py`): `DetachPart` two strings where the seed has one and no handler,
/// `SetPositionTarget` two vec3f where the seed has one, and `OnDeconstructFailed` an int and two
/// bools where the seed's handler has none; the four leaderboard requests are sent on 0x2D4 (362)
/// as their senders write them. Three trade and market events were read again by hand
/// (docs/research/protocol-map/net-events.md): `GetSpecificListingDetailsInternal` sends three
/// parameters where the seed has two, `InitiateTrade` two int64 where it has one, and
/// `TradeTerminated` is the server's (int key, int reason), which the client never sends.
#[test]
fn net_events() {
    let catalog = catalog();
    let set = set(&catalog);
    let seed = seed();
    assert_eq!(seed.events.len(), 437);
    assert_eq!(set.net_events().count(), 439);
    let clear = set.net_event("OnFloorSetCompleted").expect("by hand");
    let badge = set.net_event("OnCompletedBadge").expect("by hand");
    {
        use libretrv_schema::ParamKind::{Float, Int, ListInt, String};
        let read = vec![vec![Int, Int, Float, ListInt]];
        assert_eq!((clear.component, &clear.params_handled), (Some(313), &read));
        assert!(clear.params_sent.is_empty() && clear.notes.contains("OBSERVED"));
        let read = vec![vec![String, Int]];
        assert_eq!((badge.component, &badge.params_handled), (Some(297), &read));
        assert!(badge.params_sent.is_empty() && badge.notes.contains("OBSERVED"));
    }
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut from_s7 = BTreeMap::new();
    for event in &seed.events {
        let name = event.name.as_str();
        let def = set
            .net_event(name)
            .unwrap_or_else(|| panic!("{name} missing"));
        let sent_by_hand = {
            use libretrv_schema::ParamKind::{Int, Int64, ListInt64};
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
            "DetachPart" => Some((217, libretrv_schema::ParamKind::String)),
            "SetPositionTarget" => Some((60, libretrv_schema::ParamKind::Vec3f)),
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
        let trade_by_hand = {
            use libretrv_schema::ParamKind::{Int, Int64, String};
            match name {
                "GetSpecificListingDetailsInternal" => {
                    Some((None, vec![], vec![vec![Int64, String, String]]))
                }
                "InitiateTrade" => Some((Some(113), vec![vec![]], vec![vec![Int64, Int64]])),
                "TradeTerminated" => Some((Some(30), vec![vec![Int, Int]], vec![])),
                "SwapFavoritePositions" => {
                    Some((Some(222), vec![vec![]], vec![vec![Int, String, String]]))
                }
                _ => None,
            }
        };
        if let Some((component, handled, sent)) = trade_by_hand {
            assert_eq!(
                (def.component, &def.params_handled, &def.params_sent),
                (component, &handled, &sent),
                "{name}"
            );
            assert!(def.notes.contains("by hand"), "{name}");
            continue;
        }
        let read_by_hand = {
            use libretrv_schema::ParamKind::{Int, ListInt, ListString, String, UintOrBool};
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
        let words = |lists: &[Vec<libretrv_schema::ParamKind>]| -> BTreeSet<Vec<&'static str>> {
            lists
                .iter()
                .map(|l| l.iter().map(|k| k.as_str()).collect())
                .collect()
        };
        assert_eq!(
            words(&def.params_handled),
            event.handlers.clone().unwrap_or_default(),
            "{name}"
        );
        assert_eq!(words(&def.params_sent), event.senders, "{name}");
        let owners = &event.owners;
        let kind = if event.handlers.is_none() {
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
                for wire in owners {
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
            ("handled by one component", 257),
            ("handled by several components", 27),
            ("handled, no component", 31),
            ("sent only, component from S7", 10),
            ("sent only, no component", 99),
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
    // trvd's own field-4 literals (crates/libretrvd/src/world/net_event.rs): where the set gives a
    // component it is trvd's, the value S7 showed on the wire; the one event the exe does not
    // handle keeps its literal.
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
