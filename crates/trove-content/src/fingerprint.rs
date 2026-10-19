//! Build identity of an install: the version line of `manifest.txt` and the sha256 of
//! `Trove_x64.exe` (docs/05-recommended-architecture.md, docs/06-protocol-versioning.md).
//!
//! The version-check string the client sends in its handshakes is derived from the manifest version
//! (H11, docs/research/s2-static-exe-check.md §3.4): `STABLE-103-455-A-339046` gives `STABLE-103-455`.
//! Only the first line of `manifest.txt` is used (at most 4 KiB of the file is read).

use std::fmt;
use std::fs::File;
use std::io::{BufRead, BufReader, ErrorKind, Read};
use std::path::Path;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

use crate::error::Error;

/// File name of the patch manifest in the install root.
pub const MANIFEST_FILE_NAME: &str = "manifest.txt";
/// File name of the 64-bit client executable in the install root.
pub const EXE_FILE_NAME: &str = "Trove_x64.exe";

/// Longest first line accepted from `manifest.txt` (the real one is 31 bytes).
const MAX_VERSION_LINE: u64 = 4096;

/// Which client build an install holds.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BuildFingerprint {
    /// Version from the first line of `manifest.txt`, e.g. `STABLE-103-455-A-339046`.
    pub manifest_version: String,
    /// sha256 of `Trove_x64.exe`.
    pub exe_sha256: Sha256Digest,
}

impl BuildFingerprint {
    /// Reads `manifest.txt` (first line only) and hashes `Trove_x64.exe` under the install root.
    pub fn from_install(root: impl AsRef<Path>) -> Result<Self, Error> {
        let root = root.as_ref();
        Ok(Self {
            manifest_version: read_manifest_version(&root.join(MANIFEST_FILE_NAME))?,
            exe_sha256: sha256_file(&root.join(EXE_FILE_NAME))?,
        })
    }

    /// The version-check string: the first three dash-separated parts of the manifest version
    /// (`STABLE-103-455`). `None` if the version has fewer than three non-empty parts.
    ///
    /// The exe builds it as `{0}-{1}-{2}` from the upper-cased branch, major and minor (LOCAL, S2);
    /// the wire encoding is INFERRED until a capture confirms it, so compare it ignoring case.
    pub fn version_check_string(&self) -> Option<&str> {
        version_check_string(&self.manifest_version)
    }
}

/// The first three dash-separated parts of a manifest version, if all three are non-empty.
pub fn version_check_string(version: &str) -> Option<&str> {
    let mut parts = version.splitn(4, '-');
    let lens = [parts.next()?, parts.next()?, parts.next()?].map(str::len);
    if lens.contains(&0) {
        return None;
    }
    Some(&version[..lens[0] + lens[1] + lens[2] + 2])
}

/// Extracts the version from the first line of `manifest.txt`: `version <v>` (the 103-455 form) or
/// a line holding just `<v>`.
pub fn parse_manifest_version(first_line: &str) -> Option<&str> {
    let line = first_line.trim_start_matches('\u{feff}');
    let mut words = line.split_whitespace();
    match (words.next(), words.next(), words.next()) {
        (Some("version"), Some(version), None) => Some(version),
        (Some(version), None, None) if version != "version" => Some(version),
        _ => None,
    }
}

/// Reads the version from the first line of a `manifest.txt`.
pub fn read_manifest_version(path: &Path) -> Result<String, Error> {
    let file = File::open(path).map_err(Error::io(path))?;
    let mut line = String::new();
    BufReader::new(file.take(MAX_VERSION_LINE))
        .read_line(&mut line)
        .map_err(Error::io(path))?;
    parse_manifest_version(&line)
        .map(str::to_owned)
        .ok_or_else(|| Error::Manifest {
            path: path.to_path_buf(),
        })
}

/// Streams a file through sha256.
pub fn sha256_file(path: &Path) -> Result<Sha256Digest, Error> {
    let mut file = File::open(path).map_err(Error::io(path))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => hasher.update(&buf[..n]),
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(err) => return Err(Error::io(path)(err)),
        }
    }
    Ok(Sha256Digest(hasher.finalize().into()))
}

/// A sha256 digest; displays, parses and serializes as 64 lowercase hex digits.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Sha256Digest(pub [u8; 32]);

impl fmt::Display for Sha256Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&hex::encode(self.0))
    }
}

impl fmt::Debug for Sha256Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Sha256Digest({self})")
    }
}

/// A string that is not 64 hex digits.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("expected 64 hex digits")]
pub struct ParseDigestError;

impl FromStr for Sha256Digest {
    type Err = ParseDigestError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut out = [0u8; 32];
        hex::decode_to_slice(s, &mut out).map_err(|_| ParseDigestError)?;
        Ok(Self(out))
    }
}

impl Serialize for Sha256Digest {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Sha256Digest {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_check_string_takes_three_parts() {
        assert_eq!(
            version_check_string("STABLE-103-455-A-339046"),
            Some("STABLE-103-455")
        );
        assert_eq!(
            version_check_string("STABLE-103-455"),
            Some("STABLE-103-455")
        );
        assert_eq!(version_check_string("STABLE-103"), None);
        assert_eq!(version_check_string("STABLE--455-A"), None);
        assert_eq!(version_check_string(""), None);
    }

    #[test]
    fn manifest_first_line() {
        assert_eq!(
            parse_manifest_version("version STABLE-103-455-A-339046\r\n"),
            Some("STABLE-103-455-A-339046")
        );
        assert_eq!(
            parse_manifest_version("\u{feff}STABLE-1-2-A-3\n"),
            Some("STABLE-1-2-A-3")
        );
        assert_eq!(parse_manifest_version("version\n"), None);
        assert_eq!(parse_manifest_version("SDL2.dll:133b:1414656 x\n"), None);
        assert_eq!(parse_manifest_version(""), None);
    }

    #[test]
    fn fingerprint_from_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join(MANIFEST_FILE_NAME),
            "version STABLE-9-8-A-7\nTrove_x64.exe:00:3\n",
        )
        .expect("write");
        std::fs::write(dir.path().join(EXE_FILE_NAME), b"abc").expect("write");
        let fp = BuildFingerprint::from_install(dir.path()).expect("fingerprint");
        assert_eq!(fp.manifest_version, "STABLE-9-8-A-7");
        assert_eq!(fp.version_check_string(), Some("STABLE-9-8"));
        // sha256("abc")
        assert_eq!(
            fp.exe_sha256.to_string(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let json = serde_json::to_string(&fp).expect("json");
        assert_eq!(
            serde_json::from_str::<BuildFingerprint>(&json).expect("parse"),
            fp
        );
        assert!("xyz".parse::<Sha256Digest>().is_err());

        std::fs::write(dir.path().join(MANIFEST_FILE_NAME), "\n").expect("write");
        assert!(matches!(
            BuildFingerprint::from_install(dir.path()),
            Err(Error::Manifest { .. })
        ));
    }
}
