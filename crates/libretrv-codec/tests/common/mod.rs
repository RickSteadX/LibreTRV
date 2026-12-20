//! Helpers shared by the integration tests.

// Each test binary compiles this module and uses only some of the helpers.
#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::OnceLock;

use libretrv_codec::bytes::Bytes;
use libretrv_codec::schema::{Catalog, SchemaSet};

pub fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The committed protocol catalog, loaded once per test binary.
pub fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| match Catalog::load(workspace().join("protocol")) {
        Ok(catalog) => catalog,
        Err(err) => panic!("protocol/ does not load:\n{err}"),
    })
}

/// Schema set p1-103-453.
pub fn p1() -> &'static SchemaSet {
    catalog()
        .schema_set("p1-103-453")
        .expect("schema set p1-103-453")
}

/// Bytes from spaced hex.
pub fn hex(text: &str) -> Bytes {
    Bytes::from(hex::decode(text.split_whitespace().collect::<String>()).expect("valid hex"))
}

/// Whether `needle` occurs in `haystack`.
pub fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

/// Minimal varint encoding of `value`.
pub fn varint(value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    libretrv_codec::wire::put_varint(&mut out, value);
    out
}

/// A one-off schema set in a temporary directory: `types` and `inner` map names to ids (type id 1 for the
/// first top-level type, 0x100 for the first inner type, and so on), `messages` is the body of
/// `messages/all.yaml`.
pub fn temp_set(
    dir: &std::path::Path,
    types: &[&str],
    inner: &[&str],
    messages: &str,
) -> SchemaSet {
    let set_dir = dir.join("temp");
    std::fs::create_dir_all(set_dir.join("messages")).expect("mkdir");
    let write = |name: &str, text: &str| std::fs::write(set_dir.join(name), text).expect("write");
    let table = |names: &[&str], first: usize| -> String {
        names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                format!(
                    "{name}:\n  id: \"0x{:08X}\"\n  direction: s2c\n  connection: as\n  provenance: {{source: test}}\n",
                    first + i
                )
            })
            .collect()
    };
    write("schema.yaml", "name: temp\nstatus: provisional\n");
    write("types.yaml", &table(types, 1));
    write("inner_types.yaml", &table(inner, 0x100));
    write("messages/all.yaml", messages);
    SchemaSet::load(&set_dir).unwrap_or_else(|err| panic!("{err}"))
}

/// A set whose top-level `HOLDER` (type 1) holds a `CHAT` struct (inner type 0x100, embedded only)
/// with a personal text. It also holds a list of them, a double and a struct marked personal whose
/// type the set does not name. Last are a list of account ids and a struct marked secret.
pub fn struct_set(dir: &std::path::Path) -> SchemaSet {
    temp_set(
        dir,
        &["HOLDER"],
        &["CHAT"],
        "HOLDER:
  fields:
    - {num: 0, name: chat, kind: struct, message: CHAT}
    - {num: 1, name: entries, kind: list, items: {kind: struct, message: CHAT}, optional: true}
    - {num: 2, name: clock, kind: f64, optional: true}
    - {num: 3, name: private, kind: struct, sensitive: personal, optional: true}
    - {num: 4, name: ids, kind: list, items: {kind: int, int: u64}, sensitive: account_id, optional: true}
    - {num: 5, name: sealed, kind: struct, sensitive: secret, optional: true}
CHAT:
  fields:
    - {num: 1, name: text, kind: string, sensitive: personal}
    - {num: 4, name: channel, kind: int, int: u32, optional: true}
",
    )
}
