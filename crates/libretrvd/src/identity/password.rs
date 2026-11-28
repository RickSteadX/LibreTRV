//! Password hashes: argon2id at OWASP's minimum (19 MiB, 2 passes, 1 lane; argon2's defaults),
//! stored as PHC strings. A check of an unknown name verifies against [`DUMMY`], so it takes the
//! same work as a wrong password and the time says nothing about which names exist.

use std::sync::LazyLock;

use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use zeroize::Zeroizing;

use crate::token::{RandomError, fill_random};

/// Shortest password trvd takes.
pub(crate) const PASSWORD_MIN: usize = 8;

/// Longest password trvd takes (argon2 hashes any length; this bounds the request).
pub(crate) const PASSWORD_MAX: usize = 128;

/// Bytes of salt per hash.
const SALT_LEN: usize = 16;

/// Whether `password` is one trvd takes: [`PASSWORD_MIN`] to [`PASSWORD_MAX`] characters, no
/// control characters.
pub(crate) fn acceptable(password: &str) -> bool {
    (PASSWORD_MIN..=PASSWORD_MAX).contains(&password.chars().count())
        && !password.chars().any(char::is_control)
}

/// The argon2id PHC string of `password`, under a fresh random salt.
pub(crate) fn hash(password: &str) -> Result<String, RandomError> {
    let mut salt = Zeroizing::new([0u8; SALT_LEN]);
    fill_random(salt.as_mut())?;
    let hashed = Argon2::default()
        .hash_password_with_salt(password.as_bytes(), salt.as_ref())
        // The default parameters and a 16-byte salt are always valid.
        .map_err(|_| RandomError)?;
    Ok(hashed.to_string())
}

/// A hash of a random password nobody knows, for checks of names that do not exist.
static DUMMY: LazyLock<String> = LazyLock::new(|| {
    let mut unknown = Zeroizing::new([0u8; 24]);
    let _ = fill_random(unknown.as_mut());
    hash(&hex::encode(unknown.as_ref())).unwrap_or_default()
});

/// Whether `password` matches `stored`; with no stored hash (an unknown name) the same work is
/// done against [`DUMMY`] and the answer is no.
pub(crate) fn verify(password: &str, stored: Option<&str>) -> bool {
    let (hash, known) = match stored {
        Some(stored) => (stored, true),
        None => (DUMMY.as_str(), false),
    };
    let matches = Argon2::default()
        .verify_password(password.as_bytes(), hash)
        .is_ok();
    matches && known
}
