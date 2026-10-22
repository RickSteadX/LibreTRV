//! The generator on a tiny inline schema, and the committed output against the committed schema.

use std::fs;
use std::path::{Path, PathBuf};

use trove_proto_gen::{
    GenError, HEADER, generate_catalog, generate_mod, generate_set, module_name, type_name,
};
use trove_schema::{Catalog, SchemaSet};

const TYPES: &str = r#"
PING:
  id: "0x00000001"
  direction: c2s
  connection: world
  provenance: {source: test}
WRAP:
  id: "0x00ABCDEF"
  direction: s2c
  connection: as
  provenance: {source: test}
"#;

const INNER: &str = r#"
WRAPPED:
  id: "0x00000010"
  direction: s2c
  connection: as
  provenance: {source: test}
"#;

const MESSAGES: &str = r#"
PING:
  notes: "A <ping> [with] markup."
  fields:
    - {num: 0, name: seq, kind: int, int: u32, const: 5}
    - {num: 1, name: token, kind: string, sensitive: secret}
    - {num: 2, name: tags, kind: string, repeated: true}
    - {num: 3, name: match, kind: bool, optional: true}
    - {num: 4, name: fields, kind: int, int: u8, optional: true, const: 3}
    - {num: 5, name: field, kind: string, optional: true}
WRAP:
  envelope: {payload_field: 1, type_field: 2, inner: [WRAPPED]}
  fields:
    - {num: 1, name: body, kind: envelope_payload}
    - {num: 2, name: inner_type, kind: int, int: u32}
WRAPPED:
  fields: []
"#;

fn write_set(dir: &Path, name: &str, messages: &str) -> SchemaSet {
    let set_dir = dir.join(name);
    fs::create_dir_all(set_dir.join("messages")).expect("mkdir");
    fs::write(
        set_dir.join("schema.yaml"),
        format!(
            "name: {name}\nstatus: provisional\ndescription: tiny\nsource: tiny prior art (MIT)\n"
        ),
    )
    .expect("write");
    fs::write(set_dir.join("types.yaml"), TYPES).expect("write");
    fs::write(set_dir.join("inner_types.yaml"), INNER).expect("write");
    fs::write(set_dir.join("messages/all.yaml"), messages).expect("write");
    SchemaSet::load(&set_dir).unwrap_or_else(|err| panic!("{err}"))
}

#[test]
fn tiny_schema_generates_valid_deterministic_code() {
    let dir = tempfile::tempdir().expect("tempdir");
    let set = write_set(dir.path(), "tiny-1", MESSAGES);
    let code = generate_set(&set).expect("generates");
    assert!(code.starts_with(HEADER));
    assert_eq!(
        generate_set(&set).expect("generates again"),
        code,
        "output is deterministic"
    );
    syn::parse_file(&code).expect("output parses as Rust");

    for needle in [
        "pub struct Ping {",
        "pub seq: u32,",
        "pub token: ::trove_codec::__gen::Secret<::std::string::String>,",
        "pub tags: ::std::vec::Vec<::std::string::String>,",
        "pub r#match: ::core::option::Option<bool>,",
        "pub unknown_fields: ::std::vec::Vec<::trove_codec::__gen::RawField>,",
        "impl ::trove_codec::__gen::Message for Ping {",
        "const TYPE_ID: u32 = 0x0000_0001;",
        "const TYPE_ID: u32 = 0x00AB_CDEF;",
        "seq: 5,",
        "::trove_codec::__gen::Masked(&self.token, ::trove_codec::__gen::Sensitivity::Secret",
        "pub enum WrapInner {",
        "Wrapped(Wrapped),",
        "0x0000_0010 => { WrapInner::Wrapped(",
        "pub fn wrap(inner: impl ::core::convert::Into<WrapInner>) -> Self {",
        "pub enum AnyMessage {",
        "0x0000_0001 => { AnyMessage::Ping(",
        "pub fn decode_any(",
        "pub const SCHEMA_SET: &str = \"tiny-1\";",
        "/// A \\<ping\\> \\[with\\] markup.",
        "//! Source: tiny prior art (MIT)",
        // Schema fields named like the generated code's locals do not shadow them.
        "pub fields: ::core::option::Option<u8>,",
        "pub field: ::core::option::Option<::std::string::String>,",
        "for __field in __fields {",
        "/// Field 4: u8, optional. Constant 3 whenever the field is sent (the notes say where it was seen); the default leaves it out.",
        // The envelope parses its payload with the set's hints; a set without floats, results or net
        // events has an empty hint table and an empty `net_events`.
        "__budget.parse_nested_hinted(&self.body.0, type_id, &HINTS)",
        "_type_id: u32,",
        "-> ::core::option::Option<::trove_codec::__gen::Hint> { ::core::option::Option::None }",
        "pub static HINTS: Hints = Hints;",
        "pub mod names {}",
        "pub static SIGNATURES: &[::trove_codec::__gen::NetEventSignature] = &[];",
    ] {
        // prettyplease decides where lines break, so compare without whitespace.
        let flat: String = code.split_whitespace().collect();
        let needle_flat: String = needle.split_whitespace().collect();
        assert!(
            flat.contains(&needle_flat),
            "missing {needle:?} in:\n{code}"
        );
    }
    // Inner types are not top-level messages.
    assert!(!code.contains("AnyMessage::Wrapped("));
    // Messages without a const keep the derived Default.
    assert!(code.contains("#[derive(Clone, PartialEq, Eq, Default)]\npub struct Wrap {"));
}

#[test]
fn doubles_structs_and_lists_generate() {
    let dir = tempfile::tempdir().expect("tempdir");
    // WRAPPED is carried by WRAP and embedded by PING; PING's own fields of the new kinds.
    let messages = MESSAGES.replace(
        "    - {num: 5, name: field, kind: string, optional: true}\n",
        "    - {num: 5, name: field, kind: string, optional: true}
    - {num: 6, name: clock, kind: f64, optional: true}
    - {num: 7, name: chat, kind: struct, message: WRAPPED}
    - {num: 8, name: opaque, kind: struct}
    - {num: 9, name: names, kind: list, items: {kind: string}, sensitive: personal}
    - {num: 10, name: grid, kind: list, items: {kind: list, items: {kind: int, int: i16}}}
    - {num: 11, name: chats, kind: list, items: {kind: struct, message: WRAPPED}, optional: true}
",
    );
    let set = write_set(dir.path(), "tiny-3", &messages);
    let code = generate_set(&set).expect("generates");
    syn::parse_file(&code).expect("output parses as Rust");
    // prettyplease decides where lines break and adds trailing commas then; compare without either.
    let flatten = |text: &str| -> String {
        text.split_whitespace()
            .collect::<String>()
            .replace(",)", ")")
            .replace(",>", ">")
    };
    let flat = flatten(&code);
    for needle in [
        "pub clock: ::core::option::Option<::trove_codec::__gen::F64Bits>,",
        "pub chat: Wrapped,",
        "pub opaque: ::trove_codec::__gen::RawMessage,",
        "pub names: ::std::vec::Vec<::trove_codec::__gen::Secret<::std::string::String>>,",
        "pub grid: ::std::vec::Vec<::std::vec::Vec<i16>>,",
        "pub chats: ::core::option::Option<::std::vec::Vec<Wrapped>>,",
        "::trove_codec::__gen::f64_from(M, \"clock\", &__field.value)?",
        "::trove_codec::__gen::embedded_from::<Wrapped>(M, \"chat\", &__field.value, __budget)?",
        "::trove_codec::__gen::raw_struct_from(M, \"opaque\", &__field.value)?",
        "::trove_codec::__gen::secret_text_from(M, \"names\", __item)",
        "::trove_codec::__gen::int_from::<i16>(M, \"grid\", __item)",
        "::trove_codec::__gen::RawField::new(7, ::trove_codec::__gen::embedded_raw(__value))",
        "::trove_codec::__gen::Hidden(::trove_codec::__gen::Sensitivity::Personal)",
        "opaque: ::trove_codec::__gen::RawMessage::empty(0),",
        "/// Field 6: f64 (wire 5), optional.",
        "/// Field 7: embedded `WRAPPED` (wire 23).",
        "/// Field 10: list (wire 31) of list (wire 31) of i16.",
    ] {
        let needle_flat = flatten(needle);
        assert!(
            flat.contains(&needle_flat),
            "missing {needle:?} in:\n{code}"
        );
    }
    // An unnamed struct has no derived Default.
    assert!(!code.contains("#[derive(Clone, PartialEq, Eq, Default)]\npub struct Ping {"));
}

/// Floats, bytes and results, defaults (taken for an absent field, and the start of `Default`), the hint
/// table and the net events.
#[test]
fn floats_bytes_results_defaults_hints_and_net_events_generate() {
    let dir = tempfile::tempdir().expect("tempdir");
    let messages = MESSAGES.replace(
        "    - {num: 5, name: field, kind: string, optional: true}\n",
        "    - {num: 5, name: field, kind: string, optional: true}
    - {num: 6, name: speed, kind: f32, default: 1.0}
    - {num: 7, name: level, kind: byte}
    - {num: 8, name: outcome, kind: result, sensitive: secret, optional: true}
    - {num: 9, name: speeds, kind: list, items: {kind: f32}}
    - {num: 10, name: label, kind: string, default: \"x\"}
    - {num: 11, name: empty, kind: byte, default: 0}
",
    );
    write_set(dir.path(), "tiny-4", &messages);
    fs::write(
        dir.path().join("tiny-4/netevents.yaml"),
        "SetRotationLocal:\n  component: 23\n  params_handled:\n    - [quaternion]\n  params_sent:\n    - []\n",
    )
    .expect("write");
    let set = SchemaSet::load(dir.path().join("tiny-4")).unwrap_or_else(|err| panic!("{err}"));
    let code = generate_set(&set).expect("generates");
    syn::parse_file(&code).expect("output parses as Rust");
    let flatten = |text: &str| -> String {
        text.split_whitespace()
            .collect::<String>()
            .replace(",)", ")")
            .replace(",>", ">")
            .replace(",}", "}")
    };
    let flat = flatten(&code);
    for needle in [
        "pub speed: ::trove_codec::__gen::F32Bits,",
        "pub level: u8,",
        "pub outcome: ::core::option::Option<::trove_codec::__gen::ResultValue>,",
        "pub speeds: ::std::vec::Vec<::trove_codec::__gen::F32Bits>,",
        "::trove_codec::__gen::f32_from(M, \"speed\", &__field.value)?",
        "::trove_codec::__gen::byte_from(M, \"level\", &__field.value)?",
        "::trove_codec::__gen::result_from(M, \"outcome\", &__field.value)?",
        "::trove_codec::__gen::f32_from(M, \"speeds\", __item)",
        "::trove_codec::__gen::RawField::new(6, ::trove_codec::__gen::f32_raw(*__value))",
        "::trove_codec::__gen::RawField::new(7, ::trove_codec::__gen::byte_raw(*__value))",
        "::trove_codec::__gen::RawField::new(8, ::trove_codec::__gen::result_raw(__value))",
        // An absent field takes its default.
        "speed: speed.unwrap_or(::trove_codec::__gen::F32Bits::from_bits(0x3F80_0000)),",
        "label: label.unwrap_or_else(|| ::std::string::String::from(\"x\")),",
        "empty: empty.unwrap_or_default(),",
        "level: ::trove_codec::__gen::required(M, \"level\", level)?,",
        // `Default` starts from the defaults.
        "/// The schema's constants and defaults where it has them, empty values elsewhere.",
        "speed: ::trove_codec::__gen::F32Bits::from_bits(0x3F80_0000),",
        "label: ::std::string::String::from(\"x\"),",
        "/// Field 6: f32 (wire 5, four bytes). Default 1.0, which an absent field holds",
        "/// Field 7: byte (wire 4).",
        "/// Field 8: result (wire 6, a code and a text), optional, secret (masked in Debug).",
        "::trove_codec::__gen::Masked(&self.outcome, ::trove_codec::__gen::Sensitivity::Secret)",
        // The hint table: PING's floats (a list of them by the list field) and its result.
        "impl ::trove_codec::__gen::WireHints for Hints {",
        "(0x0000_0001, 6 | 9) => { ::core::option::Option::Some(::trove_codec::__gen::Hint::Float) }",
        "(0x0000_0001, 8) => { ::core::option::Option::Some(::trove_codec::__gen::Hint::Result) }",
        "pub static HINTS: Hints = Hints;",
        // The net events.
        "pub mod net_events {",
        "use ::trove_codec::__gen::ParamKind;",
        "pub const SET_ROTATION_LOCAL: &str = \"SetRotationLocal\";",
        "::trove_codec::__gen::net_event(SIGNATURES, name).and_then(|event| event.component)",
        "name: \"SetRotationLocal\", component: ::core::option::Option::Some(23), handled: &[&[ParamKind::Quaternion]], sent: &[&[]]",
    ] {
        let needle_flat = flatten(needle);
        assert!(
            flat.contains(&needle_flat),
            "missing {needle:?} in:\n{code}"
        );
    }
}

/// The hint table matches a run of three or more consecutive fields as a range, as clippy's
/// `manual_range_patterns` wants it, and shorter runs field by field.
#[test]
fn hinted_runs_become_ranges() {
    let dir = tempfile::tempdir().expect("tempdir");
    let messages = MESSAGES.replace(
        "    - {num: 5, name: field, kind: string, optional: true}\n",
        "    - {num: 5, name: field, kind: string, optional: true}
    - {num: 6, name: x, kind: f32, optional: true}
    - {num: 7, name: y, kind: f32, optional: true}
    - {num: 8, name: z, kind: f32, optional: true}
    - {num: 10, name: u, kind: f32, optional: true}
    - {num: 11, name: v, kind: f32, optional: true}
    - {num: 12, name: first, kind: result, optional: true}
    - {num: 13, name: second, kind: result, optional: true}
",
    );
    let set = write_set(dir.path(), "tiny-5", &messages);
    let code = generate_set(&set).expect("generates");
    syn::parse_file(&code).expect("output parses as Rust");
    let flat: String = code.split_whitespace().collect();
    for needle in ["(0x0000_0001,6..=8|10|11)=>", "(0x0000_0001,12|13)=>"] {
        assert!(flat.contains(needle), "missing {needle:?} in:\n{code}");
    }
}

/// Generated names a schema could collide with: a message named HINTS, and net events whose names give
/// one constant.
#[test]
fn hints_and_net_event_constants_are_claimed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let messages = format!("{MESSAGES}\nHINTS:\n  fields: []\n");
    let types = format!(
        "{TYPES}\nHINTS:\n  id: \"0x00000003\"\n  direction: c2s\n  connection: as\n  provenance: {{source: t}}\n"
    );
    let set_dir = dir.path().join("hints");
    fs::create_dir_all(set_dir.join("messages")).expect("mkdir");
    fs::write(
        set_dir.join("schema.yaml"),
        "name: hints\nstatus: provisional\n",
    )
    .expect("write");
    fs::write(set_dir.join("types.yaml"), types).expect("write");
    fs::write(set_dir.join("inner_types.yaml"), INNER).expect("write");
    fs::write(set_dir.join("messages/all.yaml"), messages).expect("write");
    let set = SchemaSet::load(&set_dir).unwrap_or_else(|err| panic!("{err}"));
    match generate_set(&set) {
        Err(GenError::Schema { message, .. }) => assert!(message.contains("Hints"), "{message}"),
        other => panic!("expected a collision, got {:?}", other.map(|_| "code")),
    }

    write_set(dir.path(), "events", MESSAGES);
    fs::write(
        dir.path().join("events/netevents.yaml"),
        "SetUI: {}\nSetUi: {}\n",
    )
    .expect("write");
    let set = SchemaSet::load(dir.path().join("events")).unwrap_or_else(|err| panic!("{err}"));
    match generate_set(&set) {
        Err(GenError::Schema { message, .. }) => {
            assert!(
                message.contains("both give the constant SET_UI"),
                "{message}"
            )
        }
        other => panic!("expected a collision, got {:?}", other.map(|_| "code")),
    }
}

#[test]
fn names() {
    assert_eq!(module_name("p1-103-453"), "p1_103_453");
    assert_eq!(module_name("103-x"), "set_103_x");
    assert_eq!(type_name("WORLD_CHANNEL_JOIN2"), "WorldChannelJoin2");
    assert_eq!(type_name("NET_NM"), "NetNm");
    let module = generate_mod(&["b-set", "a-set"]);
    assert!(module.starts_with(HEADER));
    let a = module.find("pub mod a_set;").expect("a_set");
    let b = module.find("pub mod b_set;").expect("b_set");
    assert!(a < b, "modules are sorted");
}

#[test]
fn colliding_names_are_rejected() {
    let dir = tempfile::tempdir().expect("tempdir");
    let messages = format!("{MESSAGES}\nWRAP_INNER:\n  fields: []\n");
    let types = format!(
        "{TYPES}\nWRAP_INNER:\n  id: \"0x00000003\"\n  direction: c2s\n  connection: as\n  provenance: {{source: t}}\n"
    );
    let set_dir = dir.path().join("clash");
    fs::create_dir_all(set_dir.join("messages")).expect("mkdir");
    fs::write(
        set_dir.join("schema.yaml"),
        "name: clash\nstatus: provisional\n",
    )
    .expect("write");
    fs::write(set_dir.join("types.yaml"), types).expect("write");
    fs::write(set_dir.join("inner_types.yaml"), INNER).expect("write");
    fs::write(set_dir.join("messages/all.yaml"), messages).expect("write");
    let set = SchemaSet::load(&set_dir).unwrap_or_else(|err| panic!("{err}"));
    match generate_set(&set) {
        Err(GenError::Schema { message, .. }) => {
            assert!(message.contains("WrapInner"), "{message}")
        }
        other => panic!(
            "expected a collision error, got {:?}",
            other.map(|_| "code")
        ),
    }
}

#[test]
fn reserved_rust_names_are_rejected() {
    let dir = tempfile::tempdir().expect("tempdir");
    let messages = MESSAGES.replace("name: match", "name: self");
    let set = write_set(dir.path(), "tiny-2", &messages);
    assert!(matches!(generate_set(&set), Err(GenError::Schema { .. })));
}

fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The same check as `cargo xtask gen-proto --check`, run by `cargo test`.
#[test]
fn committed_code_is_up_to_date() {
    let root = workspace();
    let catalog = Catalog::load(root.join("protocol")).unwrap_or_else(|err| panic!("{err}"));
    let out = root.join("crates/trove-codec/src/generated");
    for file in generate_catalog(&catalog).expect("generates") {
        let path = out.join(&file.path);
        let committed = fs::read_to_string(&path).unwrap_or_default();
        assert!(
            committed == file.contents,
            "{} is stale: run `cargo xtask gen-proto`",
            path.display()
        );
    }
}
