//! Helpers for tests that use the git-ignored key material and vectors under `secrets/`.
//!
//! Both files are optional. When one is missing the loaders print a note and return `None`,
//! and the test skips. Key bytes are never printed: [`SecretKeys`] has a redacted `Debug`,
//! errors about the key file carry no content, and [`assert_bytes_eq`] reports lengths and
//! offsets only. This module does not name the crate under test, so the library's unit tests
//! (via `#[path]`) and the integration tests share it.

// Each test binary uses only some of these helpers.
#![allow(dead_code)]

use std::fmt;
use std::path::PathBuf;

use serde::Deserialize;
use zeroize::Zeroize;

/// Key file: `key_hex` and `iv_hex` (see `docs/research/p1-frame-layer.md` section 5).
pub const KEYS_FILE: &str = "framing-p1.yaml";
/// Known-answer vectors derived from the key file (section 6).
pub const VECTORS_FILE: &str = "framing-p1-vectors.yaml";

/// `secrets/` of the workspace, or `$TROVE_SECRETS_DIR`.
pub fn secrets_dir() -> PathBuf {
    match std::env::var_os("TROVE_SECRETS_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../secrets"),
    }
}

fn read_optional(name: &str, test: &str) -> Option<String> {
    match std::fs::read_to_string(secrets_dir().join(name)) {
        Ok(text) => Some(text),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("note: {test}: secrets/{name} is absent (git-ignored); skipping");
            None
        }
        Err(err) => panic!("cannot read secrets/{name}: {}", err.kind()),
    }
}

/// The raw key and IV. Never print these.
pub struct SecretKeys {
    pub key: [u8; 16],
    pub iv: [u8; 16],
}

impl fmt::Debug for SecretKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretKeys { <redacted> }")
    }
}

impl Drop for SecretKeys {
    fn drop(&mut self) {
        self.key.zeroize();
        self.iv.zeroize();
    }
}

#[derive(Deserialize)]
struct KeyFile {
    key_hex: String,
    iv_hex: String,
}

impl Drop for KeyFile {
    fn drop(&mut self) {
        self.key_hex.zeroize();
        self.iv_hex.zeroize();
    }
}

/// Loads `secrets/framing-p1.yaml`, or prints a note and returns `None` when it is absent.
pub fn load_keys(test: &str) -> Option<SecretKeys> {
    let mut text = read_optional(KEYS_FILE, test)?;
    let parsed: Result<KeyFile, _> = serde_norway::from_str(&text);
    text.zeroize();
    // The parser's message could quote the file, so it is dropped unread.
    let Ok(file) = parsed else {
        panic!("secrets/{KEYS_FILE}: cannot read key_hex and iv_hex (details withheld)");
    };
    let (Some(key), Some(iv)) = (hex16(&file.key_hex), hex16(&file.iv_hex)) else {
        panic!("secrets/{KEYS_FILE}: key_hex and iv_hex must be 32 hex digits each");
    };
    Some(SecretKeys { key, iv })
}

fn hex16(text: &str) -> Option<[u8; 16]> {
    let mut bytes = try_hex(text)?;
    let out = <[u8; 16]>::try_from(&bytes[..]).ok();
    bytes.zeroize();
    out
}

fn try_hex(text: &str) -> Option<Vec<u8>> {
    let (pairs, odd) = text.trim().as_bytes().as_chunks::<2>();
    if !odd.is_empty() {
        return None;
    }
    pairs
        .iter()
        .map(|&[high, low]| {
            let high = char::from(high).to_digit(16)?;
            let low = char::from(low).to_digit(16)?;
            u8::try_from(high << 4 | low).ok()
        })
        .collect()
}

/// Decodes hex from the vectors file or a test literal.
pub fn hex(text: &str) -> Vec<u8> {
    try_hex(text).unwrap_or_else(|| panic!("malformed hex string of {} chars", text.len()))
}

/// Asserts equality, reporting only lengths and the first differing offset.
#[track_caller]
pub fn assert_bytes_eq(what: &str, got: &[u8], want: &[u8]) {
    if got != want {
        let first = got
            .iter()
            .zip(want)
            .position(|(a, b)| a != b)
            .unwrap_or(got.len().min(want.len()));
        panic!(
            "{what}: bytes differ (got {} bytes, want {} bytes, first difference at offset {first})",
            got.len(),
            want.len()
        );
    }
}

/// `secrets/framing-p1-vectors.yaml`; its `meta.conventions` block defines the fields.
#[derive(Deserialize)]
pub struct VectorFile {
    pub vectors: Vec<Vector>,
}

impl VectorFile {
    /// The vector called `name`; panics when it is missing.
    pub fn vector(&self, name: &str) -> &Vector {
        self.vectors
            .iter()
            .find(|vector| vector.name == name)
            .unwrap_or_else(|| panic!("vector {name} missing from {VECTORS_FILE}"))
    }
}

#[derive(Deserialize)]
pub struct Vector {
    pub name: String,
    /// `client_to_server` or `server_to_client`; absent for the informational vector.
    #[serde(default)]
    pub direction: Option<String>,
    /// Consecutive frames of one direction of one fresh connection, in order.
    #[serde(default)]
    pub frames: Vec<VectorFrame>,
    #[serde(default)]
    pub selftest: Option<SelfTest>,
    #[serde(default)]
    pub plaintext_hex: Option<String>,
    #[serde(default)]
    pub openssl_streaming_hex: Option<String>,
    #[serde(default)]
    pub p1_partial_block_hex: Option<String>,
    #[serde(default)]
    pub split: Vec<usize>,
}

#[derive(Deserialize)]
pub struct VectorFrame {
    pub flag: u8,
    /// The frame's messages; their concatenation is the payload (flag 0) or the inflated
    /// chunk (flag 1).
    pub messages_hex: Vec<String>,
    /// Flag 1 only: what this frame's chunk inflates to.
    #[serde(default)]
    pub inflated_hex: Option<String>,
    /// Bytes before padding: the messages (flag 0) or this frame's zlib bytes (flag 1).
    pub payload_hex: String,
    pub padded_hex: String,
    /// `iv` for the first frame of a direction, else the previous frame's last 16 ciphertext
    /// bytes.
    pub register_in: String,
    pub ciphertext_hex: String,
    pub wire_hex: String,
}

#[derive(Deserialize)]
pub struct SelfTest {
    pub nonce_hex: String,
    pub plain_hex: String,
    pub expect_hex: String,
}

/// Loads the vectors file, or prints a note and returns `None` when it is absent.
pub fn load_vectors(test: &str) -> Option<VectorFile> {
    let text = read_optional(VECTORS_FILE, test)?;
    match serde_norway::from_str(&text) {
        Ok(file) => Some(file),
        Err(err) => panic!("secrets/{VECTORS_FILE}: {err}"),
    }
}
