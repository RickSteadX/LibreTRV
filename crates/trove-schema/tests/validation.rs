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

    let messages = MESSAGES.replace("inner: [INNER_A]", "inner: [PING]");
    let issues = problems(&Files {
        messages: &messages,
        ..GOOD
    });
    assert_issue(&issues, "all.yaml", "PING is a top-level type");
    assert_issue(
        &issues,
        "inner_types.yaml",
        "INNER_A: inner type is not listed in any envelope",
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
