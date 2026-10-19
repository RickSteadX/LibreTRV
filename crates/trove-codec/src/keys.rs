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
    /// The secrets file has the wrong shape.
    #[error("{}: {reason}", path.display())]
    SecretsFormat {
        /// The file.
        path: PathBuf,
        /// What is wrong (never quotes the file).
        reason: String,
    },
}

fn read_location(
    item: &'static str,
    location: &KeyLocation,
    install_dir: &Path,
) -> Result<[u8; 16], KeyError> {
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
    let path = install_dir.join(relative);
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
