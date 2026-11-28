//! The client's RSA key exchange (`auth.key_exchange`, the launch kit's `[KeyExchange]
//! PublicKeyFile`): with a public key configured the client draws a fresh 16-byte AES key and IV
//! for each connection, seals each to the key with PKCS#1 v1.5, sends them as the connection's
//! first message, `KEY_EXCHANGE_DATA {0: key, 1: iv}`, still under the static key, and re-keys both
//! directions (FACT `FUN_1404e41a0`, `FUN_1404e4b50`; OBSERVED as the first AS message in spike
//! S0). trvd opens them, re-keys its side and answers `KEY_EXCHANGE {}` under the new key, after
//! which the client goes on with its handshake (the PS4 stub's order,
//! `captures/source_py/trove_login_server.py`, MIT-0; OBSERVED for PC on the rig, 103-473).
//! Every connection does it: AS, world and map data.
//!
//! Decryption is the `rsa` crate's implicit rejection on constant-time integers: a ciphertext
//! with bad padding opens to bytes made from the ciphertext and the private key, so neither the
//! answer nor its timing says whether the padding was valid (no padding oracle); a plaintext of
//! another length is folded to 16 bytes the same way. Such a client simply cannot read trvd's
//! answer. An address may run [`EXCHANGES_PER_MINUTE`] exchanges a minute.

use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, RawMessage};
use libretrv_frame::FramingKeys;
use rsa::pkcs8::{DecodePrivateKey, EncodePrivateKey, EncodePublicKey, LineEnding};
use rsa::{Pkcs1v15Encrypt, PrivateKey};
use sha2::{Digest, Sha256};
use tokio::time::Instant;
use tracing::info;
use zeroize::Zeroizing;

use crate::config::KeyExchangeMode;
use crate::net::{Conn, ConnError};
use crate::server::Shared;

/// The key exchange's private key in `auth.secrets_dir` (PKCS#8 PEM, mode 0600).
pub const KX_PRIVATE_FILE: &str = "kx.key";

/// Exchanges an address may run in a minute (a connection each); ours.
pub(crate) const EXCHANGES_PER_MINUTE: usize = 30;

/// Bits of the key `trvd auth init` makes: the client took a 2048-bit key in S0.
const KEY_BITS: usize = 2048;

/// Bytes of the AES key and of the IV.
const SECRET_LEN: usize = 16;

/// Why a connection's start was refused.
#[derive(Debug)]
pub(crate) enum KxRefusal {
    /// `require`, and the connection did not start with the exchange.
    Required,
    /// `off`, and it did.
    Off,
    /// `KEY_EXCHANGE_DATA` without its two blobs.
    Malformed,
    /// The address ran too many exchanges this minute.
    Limited,
    Conn(ConnError),
}

impl From<ConnError> for KxRefusal {
    fn from(error: ConnError) -> Self {
        Self::Conn(error)
    }
}

impl KxRefusal {
    /// What the log says.
    pub(crate) fn describe(&self) -> String {
        match self {
            Self::Required => "auth.key_exchange is require and the client did not run it (its \
                               launch kit lacks server.pem)"
                .to_owned(),
            Self::Off => "the client runs the key exchange and auth.key_exchange is off".to_owned(),
            Self::Malformed => "KEY_EXCHANGE_DATA lacks its key or IV".to_owned(),
            Self::Limited => format!(
                "the address ran more than {EXCHANGES_PER_MINUTE} key exchanges this minute"
            ),
            Self::Conn(error) => error.to_string(),
        }
    }
}

/// The connection's first real message: `first` itself, or, when `first` is
/// `KEY_EXCHANGE_DATA`, the message after the exchange (module docs).
pub(crate) async fn exchange(
    shared: &Shared,
    conn: &mut Conn,
    peer: IpAddr,
    first: RawMessage,
) -> Result<RawMessage, KxRefusal> {
    let mode = shared.auth.key_exchange;
    if first.type_id != wire::KeyExchangeData::TYPE_ID {
        return match mode {
            KeyExchangeMode::Require => Err(KxRefusal::Required),
            KeyExchangeMode::Off | KeyExchangeMode::Allow => Ok(first),
        };
    }
    let key = match (mode, &shared.auth.kx_key) {
        (KeyExchangeMode::Off, _) | (_, None) => return Err(KxRefusal::Off),
        (_, Some(key)) => Arc::clone(key),
    };
    let now = Instant::now();
    if shared.kx_recent.full(peer, now) {
        return Err(KxRefusal::Limited);
    }
    shared.kx_recent.note(peer, now);
    let data = wire::KeyExchangeData::from_raw_owned(first, conn.parse_limits())
        .map_err(|_| KxRefusal::Malformed)?;
    conn.scrub_last_segment();
    let (Some(sealed_key), Some(sealed_iv)) = (data.unknown_0, data.unknown_1) else {
        return Err(KxRefusal::Malformed);
    };
    let opened = tokio::task::spawn_blocking(move || {
        let key_bytes = open(&key, sealed_key.expose());
        let iv = open(&key, sealed_iv.expose());
        FramingKeys::new(*key_bytes, *iv)
    })
    .await
    .map_err(|_| KxRefusal::Malformed)?;
    conn.rekey(&opened);
    conn.send(&RawMessage::empty(wire::KeyExchange::TYPE_ID))
        .await?;
    info!("the key exchange re-keyed the connection");
    Ok(conn.recv().await?)
}

/// The 16 bytes sealed in `sealed` (module docs: implicit rejection, other lengths folded).
fn open(key: &PrivateKey, sealed: &[u8]) -> Zeroizing<[u8; SECRET_LEN]> {
    // Only a ciphertext of the wrong length fails, which is public.
    let plain = Zeroizing::new(key.decrypt(Pkcs1v15Encrypt, sealed).unwrap_or_default());
    let mut out = Zeroizing::new([0u8; SECRET_LEN]);
    match <[u8; SECRET_LEN]>::try_from(plain.as_slice()) {
        Ok(exact) => *out = exact,
        Err(_) => out.copy_from_slice(&Sha256::digest(plain.as_slice())[..SECRET_LEN]),
    }
    out
}

/// Reads the private key in `dir` ([`KX_PRIVATE_FILE`]).
pub(crate) fn read_key(dir: &Path) -> Result<PrivateKey, String> {
    let path = dir.join(KX_PRIVATE_FILE);
    let text = Zeroizing::new(std::fs::read_to_string(&path).map_err(|error| {
        format!(
            "auth.key_exchange needs the key {}: {error}; write it with `trvd auth init`",
            path.display()
        )
    })?);
    PrivateKey::from_pkcs8_pem(&text)
        .map_err(|error| format!("{}: not a PKCS#8 RSA key: {error}", path.display()))
}

/// A new key: its private PEM (PKCS#8) and its public PEM (SubjectPublicKeyInfo, the form the
/// client read in S0).
pub(crate) fn new_key() -> Result<(Zeroizing<String>, String), String> {
    let key = PrivateKey::new(&mut getrandom::SysRng, KEY_BITS).map_err(|e| e.to_string())?;
    let private = key
        .to_pkcs8_pem(LineEnding::LF)
        .map_err(|e| e.to_string())?;
    let public = key
        .to_public_key()
        .to_public_key_pem(LineEnding::LF)
        .map_err(|e| e.to_string())?;
    Ok((Zeroizing::new(private.to_string()), public))
}
