//! Helpers shared by the integration tests.

#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::OnceLock;

use trove_codec::bytes::Bytes;
use trove_codec::schema::{Catalog, SchemaSet};

/// The workspace root.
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
    trove_codec::wire::put_varint(&mut out, value);
    out
}
