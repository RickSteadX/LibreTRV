//! Loading the frame layer's AES key and IV from the user's install or from `secrets/framing-p1.yaml`.
//!
//! The bytes never come from this repository: the profile only says where they sit in `Trove_x64.exe` and
//! what their SHA-256 digests are, and every load checks both digests. The bytes are zeroed on drop and
//! never printed: [`fmt::Debug`] is redacted and errors name files, offsets and items, never bytes.

use std::fmt;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;
use sha2::{Digest, Sha256};
use trove_schema::{Framing, KeyLocation, KeySource, Profile};
use zeroize::{Zeroize, Zeroizing};

/// AES-128 key and IV of the frame layer.
pub struct FramingKeyMaterial {
    /// The AES-128 key.
    pub key: [u8; 16],
    /// The CFB128 initialization vector each direction of each connection starts from.
    pub iv: [u8; 16],
}

impl FramingKeyMaterial {
    /// Wraps key and IV bytes.
    pub fn new(key: [u8; 16], iv: [u8; 16]) -> Self {
        Self { key, iv }
    }

    /// Lowercase hex SHA-256 of the key (safe to log).
    pub fn key_sha256(&self) -> String {
        hex::encode(Sha256::digest(self.key))
    }

    /// Lowercase hex SHA-256 of the IV (safe to log).
    pub fn iv_sha256(&self) -> String {
        hex::encode(Sha256::digest(self.iv))
    }

    /// Checks both digests against a profile's framing section.
    pub fn verify(&self, framing: &Framing) -> Result<(), KeyError> {
        if self.key_sha256() != framing.key.sha256 {
            return Err(KeyError::DigestMismatch {
                item: "key",
                source_desc: "key material".to_owned(),
            });
        }
        if self.iv_sha256() != framing.iv.sha256 {
            return Err(KeyError::DigestMismatch {
                item: "iv",
                source_desc: "key material".to_owned(),
            });
        }
        Ok(())
    }
}

impl Clone for FramingKeyMaterial {
    fn clone(&self) -> Self {
        Self {
            key: self.key,
            iv: self.iv,
        }
    }
}

impl Drop for FramingKeyMaterial {
    fn drop(&mut self) {
        self.key.zeroize();
        self.iv.zeroize();
    }
}

impl fmt::Debug for FramingKeyMaterial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FramingKeyMaterial { key: <redacted>, iv: <redacted> }")
    }
}

/// Why key material could not be loaded. Never contains key bytes.
#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    /// A file could not be read.
    #[error("{}: {source}", path.display())]
    Io {
        /// The file.
        path: PathBuf,
        /// The error.
        #[source]
        source: std::io::Error,
    },
    /// The profile names a file outside the install directory.
    #[error("profile {item} location `{file}` is not a relative path inside the install")]
    UnsafePath {
        /// `key` or `iv`.
        item: &'static str,
        /// The file as written in the profile.
        file: String,
    },
    /// The profile's length is not the cipher's.
    #[error("profile {item} length {len} is not 16")]
    WrongLength {
        /// `key` or `iv`.
        item: &'static str,
        /// The length in the profile.
        len: u32,
    },
    /// The bytes found do not hash to the profile's digest.
    #[error("{item} from {source_desc} does not match the profile's SHA-256 digest")]
    DigestMismatch {
        /// `key` or `iv`.
        item: &'static str,
        /// Where the bytes came from (file and offset).
        source_desc: String,
    },
    /// No 16 bytes of the file hash to the profile's digest.
    #[error("no 16 bytes of {} match the profile's {item} SHA-256 digest", path.display())]
    NotFound {
        /// `key` or `iv`.
        item: &'static str,
        /// The file searched.
        path: PathBuf,
    },
    /// The secrets file has the wrong shape.
    #[error("{}: {reason}", path.display())]
    SecretsFormat {
        /// The file.
        path: PathBuf,
        /// What is wrong (never quotes the file).
        reason: String,
    },
}

/// The file a location names inside the install, after checking the location's length and path.
fn location_path(
    item: &'static str,
    location: &KeyLocation,
    install_dir: &Path,
) -> Result<PathBuf, KeyError> {
    let KeySource::Exe = location.source;
    if location.len != 16 {
        return Err(KeyError::WrongLength {
            item,
            len: location.len,
        });
    }
    let relative = Path::new(&location.file);
    if relative.as_os_str().is_empty()
        || !relative
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        return Err(KeyError::UnsafePath {
            item,
            file: location.file.clone(),
        });
    }
    Ok(install_dir.join(relative))
}

fn read_location(
    item: &'static str,
    location: &KeyLocation,
    install_dir: &Path,
) -> Result<[u8; 16], KeyError> {
    let path = location_path(item, location, install_dir)?;
    let io = |source| KeyError::Io {
        path: path.clone(),
        source,
    };
    let mut file = File::open(&path).map_err(io)?;
    file.seek(SeekFrom::Start(location.offset)).map_err(io)?;
    let mut bytes = [0u8; 16];
    file.read_exact(&mut bytes).map_err(io)?;
    let digest = hex::encode(Sha256::digest(bytes));
    if digest != location.sha256 {
        bytes.zeroize();
        return Err(KeyError::DigestMismatch {
            item,
            source_desc: format!("{} at offset 0x{:X}", path.display(), location.offset),
        });
    }
    Ok(bytes)
}

/// Reads key and IV from the user's install at the profile's offsets and checks both SHA-256 digests.
///
/// `install_dir` is the folder holding `Trove_x64.exe` (`.../Games/Trove/Live`). A digest mismatch means
/// the install is a different build than the profile describes.
pub fn load_framing_keys(
    profile: &Profile,
    install_dir: impl AsRef<Path>,
) -> Result<FramingKeyMaterial, KeyError> {
    let install_dir = install_dir.as_ref();
    let mut key = read_location("key", &profile.framing.key, install_dir)?;
    let mut iv = match read_location("iv", &profile.framing.iv, install_dir) {
        Ok(iv) => iv,
        Err(err) => {
            key.zeroize();
            return Err(err);
        }
    };
    let material = FramingKeyMaterial::new(key, iv);
    key.zeroize();
    iv.zeroize();
    tracing::debug!(
        build = %profile.build,
        install = %install_dir.display(),
        "framing key and IV read from the install and checked against the profile digests"
    );
    Ok(material)
}

/// Where [`find_framing_keys`] found the key and IV: file offsets, safe to log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoundOffsets {
    /// Offset of the key in its file.
    pub key: u64,
    /// Offset of the IV in its file.
    pub iv: u64,
}

/// Finds key and IV in the user's install by the profile's SHA-256 digests, wherever they sit in the
/// profile's files.
///
/// For a patched exe that keeps the bytes but moves them, so that [`load_framing_keys`] no longer finds
/// them at the profile's offsets (103-457 moved both 0x500 bytes down). The IV is first looked for right
/// after the key, where every build so far had it; otherwise each file is searched at 16-aligned offsets,
/// then at every offset. Only bytes whose digest matches are kept; the file buffers are zeroed.
///
/// # Errors
///
/// [`KeyError::WrongLength`], [`KeyError::UnsafePath`], [`KeyError::Io`] or [`KeyError::NotFound`].
pub fn find_framing_keys(
    profile: &Profile,
    install_dir: impl AsRef<Path>,
) -> Result<(FramingKeyMaterial, FoundOffsets), KeyError> {
    let install_dir = install_dir.as_ref();
    let framing = &profile.framing;
    let key_path = location_path("key", &framing.key, install_dir)?;
    let iv_path = location_path("iv", &framing.iv, install_dir)?;
    let read = |path: &Path| {
        std::fs::read(path)
            .map(Zeroizing::new)
            .map_err(|source| KeyError::Io {
                path: path.to_path_buf(),
                source,
            })
    };
    let key_file = read(&key_path)?;
    let key_at =
        find_by_digest(&key_file, &framing.key.sha256).ok_or_else(|| KeyError::NotFound {
            item: "key",
            path: key_path.clone(),
        })?;
    let iv_file = if iv_path == key_path {
        None
    } else {
        Some(read(&iv_path)?)
    };
    let after_key = key_at + 16;
    let iv_at = match &iv_file {
        None if key_file
            .get(after_key..after_key + 16)
            .is_some_and(|bytes| digest_matches(bytes, &framing.iv.sha256)) =>
        {
            Some(after_key)
        }
        None => find_by_digest(&key_file, &framing.iv.sha256),
        Some(file) => find_by_digest(file, &framing.iv.sha256),
    }
    .ok_or_else(|| KeyError::NotFound {
        item: "iv",
        path: iv_path.clone(),
    })?;
    let iv_source: &[u8] = iv_file.as_deref().map_or(&key_file, |file| file);
    let mut key = [0u8; 16];
    let mut iv = [0u8; 16];
    key.copy_from_slice(&key_file[key_at..key_at + 16]);
    iv.copy_from_slice(&iv_source[iv_at..iv_at + 16]);
    let material = FramingKeyMaterial::new(key, iv);
    key.zeroize();
    iv.zeroize();
    let offsets = FoundOffsets {
        key: key_at as u64,
        iv: iv_at as u64,
    };
    tracing::debug!(
        build = %profile.build,
        key_offset = format_args!("0x{:X}", offsets.key),
        iv_offset = format_args!("0x{:X}", offsets.iv),
        "framing key and IV found in the install by their digests"
    );
    Ok((material, offsets))
}

/// Whether `bytes` hash to the lowercase hex digest `sha256`.
fn digest_matches(bytes: &[u8], sha256: &str) -> bool {
    hex::encode(Sha256::digest(bytes)) == sha256
}

/// The first offset of 16 bytes in `data` that hash to `sha256`: 16-aligned offsets first, then the
/// rest.
fn find_by_digest(data: &[u8], sha256: &str) -> Option<usize> {
    let mut want = [0u8; 32];
    hex::decode_to_slice(sha256, &mut want).ok()?;
    let last = data.len().checked_sub(16)?;
    let hit = |at: usize| Sha256::digest(&data[at..at + 16]).as_slice() == want;
    (0..=last)
        .step_by(16)
        .find(|&at| hit(at))
        .or_else(|| (0..=last).filter(|at| at % 16 != 0).find(|&at| hit(at)))
}

/// A hex string that is zeroed when dropped.
#[derive(Deserialize)]
#[serde(transparent)]
struct HexSecret(String);

impl Drop for HexSecret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

#[derive(Deserialize)]
struct SecretsDoc {
    key_hex: HexSecret,
    iv_hex: HexSecret,
}

fn decode_16(path: &Path, item: &str, hex_text: &HexSecret) -> Result<[u8; 16], KeyError> {
    let mut out = [0u8; 16];
    hex::decode_to_slice(hex_text.0.trim(), &mut out).map_err(|_| {
        out.zeroize();
        KeyError::SecretsFormat {
            path: path.to_path_buf(),
            reason: format!("{item} must be 32 hex digits"),
        }
    })?;
    Ok(out)
}

/// Reads key and IV from a secrets file with top-level `key_hex` and `iv_hex` entries (other keys are
/// ignored), such as `secrets/framing-p1.yaml`. Use [`FramingKeyMaterial::verify`] to check the result
/// against a profile.
pub fn load_framing_keys_from_secrets(
    path: impl AsRef<Path>,
) -> Result<FramingKeyMaterial, KeyError> {
    let path = path.as_ref();
    let text = Zeroizing::new(
        std::fs::read_to_string(path).map_err(|source| KeyError::Io {
            path: path.to_path_buf(),
            source,
        })?,
    );
    // The parser's own message could quote a value, so only its position is reported.
    let doc: SecretsDoc = serde_norway::from_str(&text).map_err(|err| KeyError::SecretsFormat {
        path: path.to_path_buf(),
        reason: match err.location() {
            Some(at) => format!(
                "not a key file with key_hex and iv_hex (problem at line {}, column {})",
                at.line(),
                at.column()
            ),
            None => "not a key file with key_hex and iv_hex".to_owned(),
        },
    })?;
    let mut key = decode_16(path, "key_hex", &doc.key_hex)?;
    let mut iv = decode_16(path, "iv_hex", &doc.iv_hex).inspect_err(|_| key.zeroize())?;
    let material = FramingKeyMaterial::new(key, iv);
    key.zeroize();
    iv.zeroize();
    tracing::debug!(path = %path.display(), "framing key and IV read from the secrets file");
    Ok(material)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_is_redacted() {
        let material = FramingKeyMaterial::new([0x11; 16], [0x22; 16]);
        let debug = format!("{material:?}");
        assert!(!debug.contains("11") && !debug.contains("17"), "{debug}");
        assert_eq!(material.key_sha256().len(), 64);
    }

    /// An exe with key and IV moved: found by digest, next to each other or apart, aligned or not.
    #[test]
    fn moved_keys_are_found_by_digest() {
        let key = [0x5Au8; 16];
        let iv: [u8; 16] = std::array::from_fn(|i| i as u8);
        let digest = |bytes: &[u8]| hex::encode(Sha256::digest(bytes));
        let dir = tempfile::tempdir().expect("tempdir");
        let profile_for = |key_offset: u64, iv_offset: u64| {
            let yaml = format!(
                "build: T\nmanifest_version: T\nstatus: provisional\nschema_set: s\nexecutables: {{}}\n\
                 version_check: {{value: T, status: inferred, rule: r}}\n\
                 framing:\n  cipher: aes-128-cfb128\n  padding: x923-16\n  compression: zlib-per-direction-sync-flush\n\
                 \x20 key: {{source: exe, file: Trove_x64.exe, offset: \"0x{key_offset:X}\", len: 16, sha256: {}}}\n\
                 \x20 iv: {{source: exe, file: Trove_x64.exe, offset: \"0x{iv_offset:X}\", len: 16, sha256: {}}}\n\
                 \x20 status: inferred\n",
                digest(&key),
                digest(&iv)
            );
            let path = dir.path().join("T.yaml");
            std::fs::write(&path, yaml).expect("write profile");
            Profile::load(&path).expect("profile")
        };
        for (key_at, iv_at) in [(0x400usize, 0x410usize), (0x123, 0x133), (0x40, 0x900)] {
            let mut exe = vec![0xEEu8; 0x1000];
            exe[key_at..key_at + 16].copy_from_slice(&key);
            exe[iv_at..iv_at + 16].copy_from_slice(&iv);
            std::fs::write(dir.path().join("Trove_x64.exe"), &exe).expect("write exe");
            // The profile's offsets are stale, so the plain load fails and the search finds both.
            let profile = profile_for(0x800, 0x810);
            assert!(load_framing_keys(&profile, dir.path()).is_err());
            let (material, at) = find_framing_keys(&profile, dir.path()).expect("found");
            assert_eq!((material.key, material.iv), (key, iv));
            assert_eq!(
                at,
                FoundOffsets {
                    key: key_at as u64,
                    iv: iv_at as u64
                }
            );
        }
        let exe = vec![0xEEu8; 0x1000];
        std::fs::write(dir.path().join("Trove_x64.exe"), &exe).expect("write exe");
        let err = find_framing_keys(&profile_for(0, 16), dir.path()).expect_err("absent");
        assert!(
            matches!(err, KeyError::NotFound { item: "key", .. }),
            "{err}"
        );
    }

    #[test]
    fn secrets_errors_do_not_quote_values() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("k.yaml");
        std::fs::write(
            &path,
            "key_hex: 00112233445566778899aabbccddeeff\niv_hex: 0011\n",
        )
        .expect("write");
        let err = load_framing_keys_from_secrets(&path).expect_err("short iv");
        let text = err.to_string();
        assert!(text.contains("iv_hex must be 32 hex digits"), "{text}");
        assert!(!text.contains("0011"), "{text}");

        std::fs::write(&path, "key_hex: [1, 2]\niv_hex: 00\n").expect("write");
        let text = load_framing_keys_from_secrets(&path)
            .expect_err("bad shape")
            .to_string();
        assert!(!text.contains("[1, 2]"), "{text}");

        std::fs::write(
            &path,
            "key_hex: 000102030405060708090a0b0c0d0e0f\niv_hex: \"101112131415161718191a1b1c1d1e1f\"\nother: 1\n",
        )
        .expect("write");
        let material = load_framing_keys_from_secrets(&path).expect("loads");
        assert_eq!(material.key[15], 0x0f);
        assert_eq!(material.iv[0], 0x10);
    }
}
