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
        "/// Field 4: u8, optional. Prior art always sent 3 when it sent the field; the default leaves it out.",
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
