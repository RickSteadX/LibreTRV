//! Validation of small inline catalogs: each broken variant must fail with an issue that names the file and
//! the key path.

use std::fs;
use std::path::Path;

use trove_schema::{Catalog, LoadError};

const SCHEMA: &str = "name: mini\nstatus: provisional\nsource: test\n";

const TYPES: &str = r#"
PING:
  id: "0x00000001"
  direction: c2s
  connection: world
  provenance: {source: test}
WRAP:
  id: "0x00000002"
  direction: s2c
  connection: as
  provenance: {source: test, exe_hits: 10}
"#;

const INNER: &str = r#"
INNER_A:
  id: "0x00000010"
  direction: s2c
  connection: as
  provenance: {source: test}
"#;

const MESSAGES: &str = r#"
PING:
  fields:
    - {num: 0, name: seq, kind: int, int: u32}
    - {num: 1, name: who, kind: message, message: PERSON}
WRAP:
  envelope: {payload_field: 1, type_field: 2, inner: [INNER_A]}
  fields:
    - {num: 1, name: body, kind: envelope_payload}
    - {num: 2, name: inner_type, kind: int, int: u32}
INNER_A:
  fields:
    - {num: 0, name: text, kind: string, sensitive: personal}
PERSON:
  fields:
    - {num: 0, name: account, kind: int, int: u64, sensitive: account_id}
"#;

const PROFILE: &str = r#"
build: TEST-1-2-A-3
manifest_version: TEST-1-2-A-3
status: provisional
schema_set: mini
executables:
  Game.exe: 0000000000000000000000000000000000000000000000000000000000000001
version_check: {value: TEST-1-2, status: inferred, rule: test}
framing:
  cipher: aes-128-cfb128
  padding: x923-16
  compression: zlib-per-direction-sync-flush
  key: {source: exe, file: Game.exe, offset: "0x10", len: 16, sha256: 0000000000000000000000000000000000000000000000000000000000000002}
  iv: {source: exe, file: Game.exe, offset: "0x20", len: 16, sha256: 0000000000000000000000000000000000000000000000000000000000000003}
  status: inferred
"#;

struct Files<'a> {
    types: &'a str,
    inner: &'a str,
    messages: &'a str,
    profile: &'a str,
}

const GOOD: Files<'static> = Files {
    types: TYPES,
    inner: INNER,
    messages: MESSAGES,
    profile: PROFILE,
};

fn write(root: &Path, files: &Files<'_>) {
    let set = root.join("schemas/mini");
    fs::create_dir_all(set.join("messages")).expect("mkdir");
    fs::create_dir_all(root.join("profiles")).expect("mkdir");
    fs::write(set.join("schema.yaml"), SCHEMA).expect("write");
    fs::write(set.join("types.yaml"), files.types).expect("write");
    fs::write(set.join("inner_types.yaml"), files.inner).expect("write");
    fs::write(set.join("messages/all.yaml"), files.messages).expect("write");
    fs::write(root.join("profiles/TEST-1-2-A-3.yaml"), files.profile).expect("write");
}

fn load(files: &Files<'_>) -> Result<Catalog, LoadError> {
    let dir = tempfile::tempdir().expect("tempdir");
    write(dir.path(), files);
    Catalog::load(dir.path())
}

/// Loads `files`, expects failure, and returns every issue rendered as one string per line.
fn problems(files: &Files<'_>) -> Vec<String> {
    match load(files) {
        Ok(_) => panic!("expected the catalog to be rejected"),
        Err(err) => {
            let issues: Vec<String> = err.issues().iter().map(ToString::to_string).collect();
            assert!(!issues.is_empty(), "expected validation issues, got {err}");
            issues
        }
    }
}

fn assert_issue(issues: &[String], file_suffix: &str, needle: &str) {
    assert!(
        issues
            .iter()
            .any(|i| i.contains(file_suffix) && i.contains(needle)),
        "no issue in {file_suffix} mentioning {needle:?}; got:\n{}",
        issues.join("\n")
    );
}

#[test]
fn good_catalog_loads() {
    let catalog = load(&GOOD).unwrap_or_else(|err| panic!("{err}"));
    let set = catalog.schema_set("mini").expect("mini");
    assert_eq!(
        set.message("PERSON").map(|m| m.role),
        Some(trove_schema::MessageRole::Struct)
    );
    assert!(catalog.profile_by_version_check("test-1-2").is_some());
}

#[test]
fn duplicate_type_id() {
    let types = TYPES.replace("\"0x00000002\"", "\"0x00000001\"");
    let issues = problems(&Files {
        types: &types,
        ..GOOD
    });
    assert_issue(&issues, "types.yaml", "type id 0x00000001 is also used by");
}

#[test]
fn duplicate_names() {
    let inner = format!(
        "{INNER}\nPING:\n  id: \"0x00000011\"\n  direction: s2c\n  connection: as\n  provenance: {{source: t}}\n"
    );
    let issues = problems(&Files {
        inner: &inner,
        ..GOOD
    });
    assert_issue(
        &issues,
        "inner_types.yaml",
        "PING: type name is already defined",
    );

    let types = format!(
        "{TYPES}\nPING:\n  id: \"0x00000003\"\n  direction: c2s\n  connection: world\n  provenance: {{source: t}}\n"
    );
    let issues = problems(&Files {
        types: &types,
        ..GOOD
    });
    assert_issue(&issues, "types.yaml", "duplicate key `PING`");
}

#[test]
fn dangling_references() {
    let messages = MESSAGES.replace("message: PERSON", "message: NOBODY");
    let issues = problems(&Files {
        messages: &messages,
        ..GOOD
    });
    assert_issue(
        &issues,
        "all.yaml",
        "PING.fields (num 1): unknown message `NOBODY`",
    );
    assert_issue(&issues, "all.yaml", "PERSON: message is not in types.yaml");

    let messages = MESSAGES.replace(
        "kind: string, sensitive: personal",
        "kind: blob, codec: Nope",
    );
    let issues = problems(&Files {
        messages: &messages,
        ..GOOD
    });
    assert_issue(&issues, "all.yaml", "unknown blob codec `Nope`");

    let types = format!(
        "{TYPES}\nORPHAN:\n  id: \"0x00000005\"\n  direction: c2s\n  connection: world\n  provenance: {{source: t}}\n"
    );
    let issues = problems(&Files {
        types: &types,
        ..GOOD
    });
    assert_issue(
        &issues,
        "types.yaml",
        "ORPHAN: type 0x00000005 has no message definition",
    );
}

#[test]
fn field_number_collisions_and_order() {
    let messages = MESSAGES.replace("{num: 1, name: who", "{num: 0, name: who");
    let issues = problems(&Files {
        messages: &messages,
        ..GOOD
    });
    assert_issue(
        &issues,
        "all.yaml",
        "PING.fields[1]: field number 0 is used twice",
    );

    let messages = MESSAGES.replace(
        "    - {num: 0, name: seq, kind: int, int: u32}\n    - {num: 1, name: who, kind: message, message: PERSON}",
        "    - {num: 1, name: who, kind: message, message: PERSON}\n    - {num: 0, name: seq, kind: int, int: u32}",
    );
    let issues = problems(&Files {
        messages: &messages,
        ..GOOD
    });
    assert_issue(&issues, "all.yaml", "ascending number");
}

#[test]
fn unknown_inner_ids() {
    let messages = MESSAGES.replace("inner: [INNER_A]", "inner: [INNER_A, INNER_B]");
    let issues = problems(&Files {
        messages: &messages,
        ..GOOD
    });
    assert_issue(
        &issues,
        "all.yaml",
        "WRAP.envelope.inner: unknown inner type `INNER_B`",
    );

    // An envelope may carry a top-level type; INNER_A, carried by none and embedded by no struct, is then
    // left over.
    let messages = MESSAGES.replace("inner: [INNER_A]", "inner: [PING]");
    let issues = problems(&Files {
        messages: &messages,
        ..GOOD
    });
    assert_issue(
        &issues,
        "inner_types.yaml",
        "INNER_A: inner type is not listed in any envelope's `inner`, and no `struct` field embeds it",
    );
    assert!(!issues.iter().any(|i| i.contains("PING")), "{issues:?}");
    let messages = MESSAGES.replace("inner: [INNER_A]", "inner: [INNER_A, PING]");
    let catalog = load(&Files {
        messages: &messages,
        ..GOOD
    })
    .unwrap_or_else(|err| panic!("{err}"));
    let set = catalog.schema_set("mini").expect("mini");
    let wrap = set.message("WRAP").and_then(|m| m.envelope.as_ref());
    assert_eq!(
        wrap.and_then(|env| set.inner_message(env, 1))
            .map(|m| m.name.as_str()),
        Some("PING")
    );

    let inner = format!(
        "{INNER}\nINNER_B:\n  id: \"0x00000010\"\n  direction: s2c\n  connection: as\n  provenance: {{source: t}}\n"
    );
    let messages = format!(
        "{}\nINNER_B: {{fields: []}}\n",
        MESSAGES.replace("inner: [INNER_A]", "inner: [INNER_A, INNER_B]")
    );
    let issues = problems(&Files {
        inner: &inner,
        messages: &messages,
        ..GOOD
    });
    assert_issue(&issues, "all.yaml", "share id 0x00000010");
}

#[test]
fn profile_with_unknown_set() {
    let profile = PROFILE.replace("schema_set: mini", "schema_set: nope");
    let issues = problems(&Files {
        profile: &profile,
        ..GOOD
    });
    assert_issue(
        &issues,
        "TEST-1-2-A-3.yaml",
        "schema_set: unknown schema set `nope`",
    );
}

#[test]
fn profile_shape_errors() {
    let profile = PROFILE
        .replace(
            "len: 16, sha256: 0000000000000000000000000000000000000000000000000000000000000002",
            "len: 8, sha256: 12",
        )
        .replace(
            "file: Game.exe, offset: \"0x20\"",
            "file: ../Game.exe, offset: \"32\"",
        );
    let issues = problems(&Files {
        profile: &profile,
        ..GOOD
    });
    assert_issue(
        &issues,
        "TEST-1-2-A-3.yaml",
        "framing.key.len: the cipher needs 16 bytes",
    );
    assert_issue(
        &issues,
        "TEST-1-2-A-3.yaml",
        "framing.key.sha256: must be 64 hex digits",
    );
    assert_issue(
        &issues,
        "TEST-1-2-A-3.yaml",
        "framing.iv.file: must be a relative path",
    );
    assert_issue(&issues, "TEST-1-2-A-3.yaml", "framing.iv.offset");

    let profile = PROFILE.replace("build: TEST-1-2-A-3", "build: OTHER");
    let issues = problems(&Files {
        profile: &profile,
        ..GOOD
    });
    assert_issue(
        &issues,
        "TEST-1-2-A-3.yaml",
        "build: build `OTHER` must equal the file name",
    );
}

#[test]
fn field_attribute_errors() {
    let messages = MESSAGES.replace("kind: int, int: u32}", "kind: string, int: u32}");
    let issues = problems(&Files {
        messages: &messages,
        ..GOOD
    });
    assert_issue(
        &issues,
        "all.yaml",
        "PING.fields[0]: attribute(s) int do not apply",
    );

    let messages = MESSAGES.replace("kind: int, int: u32}", "kind: int, int: u8, const: 300}");
    let issues = problems(&Files {
        messages: &messages,
        ..GOOD
    });
    assert_issue(
        &issues,
        "all.yaml",
        "PING.fields[0].const: const 300 does not fit u8",
    );

    let messages = MESSAGES.replace(
        "name: text, kind: string, sensitive: personal",
        "name: Text, kind: string",
    );
    let issues = problems(&Files {
        messages: &messages,
        ..GOOD
    });
    assert_issue(&issues, "all.yaml", "field name `Text` is not snake_case");

    let messages = MESSAGES.replace(
        "{num: 1, name: body, kind: envelope_payload}",
        "{num: 1, name: body, kind: bytes}",
    );
    let issues = problems(&Files {
        messages: &messages,
        ..GOOD
    });
    assert_issue(
        &issues,
        "all.yaml",
        "WRAP.envelope: payload_field 1 (`body`) must have kind envelope_payload",
    );

    let messages = MESSAGES.replace("kind: int, int: u32}", "kind: int, int: u32, typo: 1}");
    let issues = problems(&Files {
        messages: &messages,
        ..GOOD
    });
    assert_issue(&issues, "all.yaml", "unknown field `typo`");
}

#[test]
fn struct_cycles_are_rejected() {
    let messages = MESSAGES.replace(
        "    - {num: 0, name: account, kind: int, int: u64, sensitive: account_id}",
        "    - {num: 0, name: account, kind: int, int: u64, sensitive: account_id}\n    - {num: 1, name: me, kind: message, message: PERSON}",
    );
    let issues = problems(&Files {
        messages: &messages,
        ..GOOD
    });
    assert_issue(&issues, "all.yaml", "PERSON -> PERSON");
}

#[test]
fn every_problem_is_reported_at_once() {
    let types = TYPES.replace("\"0x00000002\"", "\"0x00000001\"");
    let messages = MESSAGES.replace("message: PERSON", "message: NOBODY");
    let profile = PROFILE.replace("schema_set: mini", "schema_set: nope");
    let issues = problems(&Files {
        types: &types,
        inner: INNER,
        messages: &messages,
        profile: &profile,
    });
    assert!(issues.len() >= 3, "{issues:#?}");
}

#[test]
fn type_ids_must_be_plain_hex() {
    // `u32::from_str_radix` alone would take the sign.
    let types = TYPES.replace("\"0x00000002\"", "\"0x+0000002\"");
    let issues = problems(&Files {
        types: &types,
        ..GOOD
    });
    assert_issue(&issues, "types.yaml", "WRAP.id");
}

#[test]
fn enum_values_reject_unknown_keys() {
    let dir = tempfile::tempdir().expect("tempdir");
    write(dir.path(), &GOOD);
    let enums = dir.path().join("schemas/mini/enums");
    fs::create_dir_all(&enums).expect("mkdir");
    fs::write(
        enums.join("kind.yaml"),
        "kind:\n  repr: u8\n  values:\n    first: {value: 1, note: \"typo for notes\"}\n",
    )
    .expect("write");
    let issues: Vec<String> = match Catalog::load(dir.path()) {
        Ok(_) => panic!("a typo in an enum value must be rejected"),
        Err(err) => err.issues().iter().map(ToString::to_string).collect(),
    };
    assert_issue(&issues, "kind.yaml", "");
}

#[test]
fn manifest_versions_are_unique() {
    let dir = tempfile::tempdir().expect("tempdir");
    write(dir.path(), &GOOD);
    // A second build claiming the same install (different exe digest, same manifest version).
    let other = PROFILE
        .replace("build: TEST-1-2-A-3", "build: TEST-1-2-B-4")
        .replace(
            "Game.exe: 0000000000000000000000000000000000000000000000000000000000000001",
            "Game.exe: 0000000000000000000000000000000000000000000000000000000000000004",
        );
    fs::write(dir.path().join("profiles/TEST-1-2-B-4.yaml"), other).expect("write");
    let issues: Vec<String> = match Catalog::load(dir.path()) {
        Ok(_) => panic!("two profiles for one manifest version must be rejected"),
        Err(err) => err.issues().iter().map(ToString::to_string).collect(),
    };
    assert_issue(
        &issues,
        "TEST-1-2-B-4.yaml",
        "manifest_version: is also the manifest version of TEST-1-2-A-3",
    );
}

/// CHAT (inner type 0x20, carried by no envelope) and fields of the new kinds on PING.
fn struct_files(fields: &str, chat: &str) -> (String, String) {
    let inner = format!(
        "{INNER}CHAT:\n  id: \"0x00000020\"\n  direction: s2c\n  connection: as\n  provenance: {{source: t}}\n"
    );
    let messages = format!("{MESSAGES}CHAT:\n  fields:\n{chat}").replace(
        "    - {num: 1, name: who, kind: message, message: PERSON}\n",
        &format!("    - {{num: 1, name: who, kind: message, message: PERSON}}\n{fields}"),
    );
    (inner, messages)
}

const CHAT: &str = "    - {num: 1, name: text, kind: string, sensitive: personal}\n";

#[test]
fn doubles_structs_and_lists_load() {
    use trove_schema::{FieldKind, IntType, Sensitivity};

    let (inner, messages) = struct_files(
        "    - {num: 2, name: clock, kind: f64, optional: true}
    - {num: 3, name: chat, kind: struct, message: CHAT}
    - {num: 4, name: anything, kind: struct, sensitive: personal}
    - {num: 5, name: chats, kind: list, items: {kind: struct, message: CHAT}, repeated: true}
    - {num: 6, name: grid, kind: list, items: {kind: list, items: {kind: int, int: i32}}}
    - {num: 7, name: ids, kind: list, items: {kind: int, int: u64}, sensitive: account_id}
    - {num: 8, name: wrapped, kind: struct, message: WRAP, optional: true}
",
        CHAT,
    );
    let catalog = load(&Files {
        inner: &inner,
        messages: &messages,
        ..GOOD
    })
    .unwrap_or_else(|err| panic!("{err}"));
    let set = catalog.schema_set("mini").expect("mini");
    let ping = set.message("PING").expect("PING");
    let kind = |num: u32| &ping.field(num).expect("field").kind;
    assert_eq!(kind(2), &FieldKind::F64);
    assert_eq!(
        kind(3),
        &FieldKind::Struct {
            message: Some("CHAT".into())
        }
    );
    assert_eq!(kind(4), &FieldKind::Struct { message: None });
    assert_eq!(
        kind(6),
        &FieldKind::List {
            items: Box::new(FieldKind::List {
                items: Box::new(FieldKind::Int {
                    ty: IntType::I32,
                    enum_name: None
                })
            })
        }
    );
    assert_eq!(kind(5).with_items().count(), 2);
    assert_eq!(
        [kind(2), kind(3), kind(6)].map(FieldKind::wire),
        [Some(5), Some(23), Some(31)]
    );
    assert_eq!(
        ping.field(7).map(|f| f.sensitive),
        Some(Sensitivity::AccountId)
    );
    // An inner type embedded only is valid, and a struct of its id reads as it.
    assert_eq!(
        set.embedded_message(0x20).map(|m| m.name.as_str()),
        Some("CHAT")
    );
    assert_eq!(
        set.embedded_message(2).map(|m| m.name.as_str()),
        Some("WRAP")
    );
    assert!(set.embedded_message(0x99).is_none());
    assert!(set.holds_sensitive(set.message("PING").expect("PING")));
}

/// An envelope counts one budget slot per field of its own, so it takes no struct or list field.
#[test]
fn envelopes_take_no_struct_or_list_fields() {
    for field in [
        "    - {num: 3, name: tags, kind: list, items: {kind: int, int: u32}}\n",
        "    - {num: 3, name: tag, kind: struct, optional: true}\n",
    ] {
        let messages = MESSAGES.replace(
            "    - {num: 2, name: inner_type, kind: int, int: u32}\n",
            &format!("    - {{num: 2, name: inner_type, kind: int, int: u32}}\n{field}"),
        );
        let issues = problems(&Files {
            messages: &messages,
            ..GOOD
        });
        assert_issue(
            &issues,
            "all.yaml",
            "WRAP.fields (num 3): an envelope cannot have struct or list fields of its own",
        );
    }
}

/// Marks on blob parts: personal or secret, on the layout a transform wraps, once per part.
#[test]
fn blob_marks() {
    use trove_schema::{BlobPart, Sensitivity};

    let load_blobs = |blobs: &str| {
        let dir = tempfile::tempdir().expect("tempdir");
        let messages = MESSAGES.replace(
            "    - {num: 1, name: who, kind: message, message: PERSON}\n",
            "    - {num: 1, name: who, kind: message, message: PERSON}\n    - {num: 2, name: state, kind: blob, codec: Packed, optional: true}\n",
        );
        write(
            dir.path(),
            &Files {
                messages: &messages,
                ..GOOD
            },
        );
        fs::write(dir.path().join("schemas/mini/blobs.yaml"), blobs).expect("write");
        Catalog::load(dir.path())
    };
    let good = "Entity:\n  layout: an entity\n  marks:\n    - {part: entity_name, sensitive: personal}\n\
                Packed:\n  layout: zlib\n  wraps: Entity\n  transform: zlib\n";
    let catalog = load_blobs(good).unwrap_or_else(|err| panic!("{err}"));
    let set = catalog.schema_set("mini").expect("mini");
    let marks = set.blob_marks("Packed");
    assert_eq!(marks.len(), 1);
    assert_eq!(
        (marks[0].part, marks[0].sensitive),
        (BlobPart::EntityName, Sensitivity::Personal)
    );
    assert!(set.holds_sensitive(set.message("PING").expect("PING")));
    for (blobs, needle) in [
        (
            good.replace("sensitive: personal", "sensitive: account_id"),
            "a blob part is marked personal or secret",
        ),
        (
            good.replace(
                "transform: zlib\n",
                "transform: zlib\n  marks: [{part: entity_name, sensitive: secret}]\n",
            ),
            "marks go on the layout a transform wraps",
        ),
        (
            good.replace(
                "    - {part: entity_name, sensitive: personal}\n",
                "    - {part: entity_name, sensitive: personal}\n    - {part: entity_name, sensitive: secret}\n",
            ),
            "part entity_name is marked twice",
        ),
        (
            good.replace("part: entity_name", "part: nickname"),
            "unknown variant `nickname`",
        ),
    ] {
        match load_blobs(&blobs) {
            Ok(_) => panic!("expected {needle:?}"),
            Err(err) => {
                let issues: Vec<String> = err.issues().iter().map(ToString::to_string).collect();
                assert_issue(&issues, "blobs.yaml", needle);
            }
        }
    }
}

#[test]
fn struct_and_list_errors() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "    - {num: 2, name: bad, kind: list}\n",
            CHAT,
            "kind list needs `items",
        ),
        (
            "    - {num: 2, name: bad, kind: string, items: {kind: int, int: u8}}\n",
            CHAT,
            "attribute(s) items do not apply to kind",
        ),
        (
            "    - {num: 2, name: bad, kind: list, items: {kind: envelope_payload}}\n",
            CHAT,
            "a list item cannot be an envelope payload",
        ),
        (
            "    - {num: 2, name: bad, kind: list, items: {kind: int}}\n",
            CHAT,
            "PING.fields[2].items: kind int needs",
        ),
        (
            "    - {num: 2, name: bad, kind: struct, message: PERSON}\n",
            CHAT,
            "kind struct embeds `PERSON`, which has no type id",
        ),
        (
            "    - {num: 2, name: bad, kind: struct, message: NOBODY}\n",
            CHAT,
            "unknown message `NOBODY`",
        ),
        (
            "    - {num: 2, name: bad, kind: list, items: {kind: message, message: NOBODY}}\n",
            CHAT,
            "unknown message `NOBODY`",
        ),
        (
            "    - {num: 2, name: bad, kind: f64, sensitive: secret}\n",
            CHAT,
            "sensitive: secret does not apply to kind f64",
        ),
        (
            "    - {num: 2, name: bad, kind: list, items: {kind: struct}, sensitive: account_id}\n",
            CHAT,
            "sensitive: account_id does not apply to kind list",
        ),
        (
            "    - {num: 2, name: bad, kind: f64, const: 1}\n",
            CHAT,
            "const is only supported on int, bool, string and bytes fields",
        ),
        (
            "    - {num: 2, name: bad, kind: bytes, const: \"0g\"}\n",
            CHAT,
            "a bytes const is hex text",
        ),
        // The redactor rewrites text under a personal mark, and keeps booleans and doubles under any.
        (
            "    - {num: 2, name: bad, kind: list, items: {kind: int, int: u8}, sensitive: personal}\n",
            CHAT,
            "sensitive: personal does not apply to kind list",
        ),
        (
            "    - {num: 2, name: bad, kind: list, items: {kind: bool}, sensitive: secret}\n",
            CHAT,
            "sensitive: secret does not apply to kind list",
        ),
        (
            "    - {num: 2, name: bad, kind: string, free_text: true}\n",
            CHAT,
            "free_text applies to string fields marked personal only",
        ),
        (
            "    - {num: 2, name: bad, kind: bytes, sensitive: personal, free_text: true}\n",
            CHAT,
            "free_text applies to string fields marked personal only",
        ),
        (
            "    - {num: 2, name: bad, kind: list, items: {kind: int, int: u8}, force_wire: varint}\n",
            CHAT,
            "force_wire only applies to int fields",
        ),
        (
            "    - {num: 2, name: bad, kind: list, items: {kind: int, int: u8, codec: X}}\n",
            CHAT,
            "attribute(s) codec do not apply to kind",
        ),
        (
            "",
            "    - {num: 0, name: again, kind: list, items: {kind: struct, message: CHAT}}\n",
            "nested messages form a cycle: CHAT -> CHAT",
        ),
    ];
    for (fields, chat, needle) in cases {
        let (inner, messages) = struct_files(fields, chat);
        let issues = problems(&Files {
            inner: &inner,
            messages: &messages,
            ..GOOD
        });
        assert_issue(&issues, "all.yaml", needle);
    }
}
