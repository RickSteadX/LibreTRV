//! Session tokens: random, compared in constant time, wiped on drop, never printed.
//!
//! The AS issues the token the client echoes in `WORLD_LOGIN` (`AUTH_RESP1`), a second one it
//! may echo in `SD_LOGIN_FOLLOWUP` (`AUTH_RESP2`), and the world login issues the token the
//! map-data connection presents (`WORLD_LOGIN_FINISHED`). They live in memory only, inside the
//! session registry, and die with the session.

use std::fmt;

use zeroize::{Zeroize, ZeroizeOnDrop};

/// Why no token could be made: the operating system's random source failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the system random number generator failed")]
pub struct RandomError;

/// Fills `buf` from the operating system's random source.
pub(crate) fn fill_random(buf: &mut [u8]) -> Result<(), RandomError> {
    getrandom::fill(buf).map_err(|_| RandomError)
}

/// A 64-bit session token.
///
/// `Debug` prints `<token>`; there is no `Display`. The bytes are wiped when the value is
/// dropped. Equality is only through [`Token::matches`], which runs in constant time.
pub(crate) struct Token([u8; 8]);

impl Token {
    /// A token in `1..2^63`: positive as an i64, as P1 stores `AUTH_RESP1` field 0
    /// (docs/research/p1-message-layer.md section 3.1).
    pub(crate) fn positive_i63() -> Result<Self, RandomError> {
        loop {
            let mut bytes = [0u8; 8];
            fill_random(&mut bytes)?;
            let value = u64::from_le_bytes(bytes) >> 1;
            bytes.zeroize();
            if value != 0 {
                return Ok(Self(value.to_le_bytes()));
            }
        }
    }

    /// A token in `1..2^31`: positive as an i32, for `WORLD_LOGIN_FINISHED` field 1. INFERRED: the
    /// client keeps that token in a 32-bit slot and sends it back in `WORLD_POST_LOGIN_ACK`, so a
    /// wider value may not survive the trip (static reading of the 103-457 client's login-result
    /// handler, 2026-10-21; S1's values were redacted, so their width is unknown).
    pub(crate) fn positive_i31() -> Result<Self, RandomError> {
        loop {
            let mut bytes = [0u8; 4];
            fill_random(&mut bytes)?;
            let value = u64::from(u32::from_le_bytes(bytes) >> 1);
            bytes.zeroize();
            if value != 0 {
                return Ok(Self(value.to_le_bytes()));
            }
        }
    }

    /// A token in `min..2^63`, for [`crate::protocol::auth_resp2`].
    pub(crate) fn in_range(min: u64) -> Result<Self, RandomError> {
        let span = (1u64 << 63) - min;
        let mut bytes = [0u8; 8];
        fill_random(&mut bytes)?;
        // The modulo bias is irrelevant here: the token only has to be unpredictable.
        let value = min + u64::from_le_bytes(bytes) % span;
        bytes.zeroize();
        Ok(Self(value.to_le_bytes()))
    }

    /// The token as an i64 (all tokens are below 2^63).
    pub(crate) fn as_i64(&self) -> i64 {
        i64::from_le_bytes(self.0)
    }

    /// The token as a u64.
    pub(crate) fn as_u64(&self) -> u64 {
        u64::from_le_bytes(self.0)
    }

    /// Whether `presented` equals the token, in time independent of where they differ.
    pub(crate) fn matches(&self, presented: i64) -> bool {
        let mut presented = presented.to_le_bytes();
        let equal = constant_time_eq(&self.0, &presented);
        presented.zeroize();
        equal
    }
}

impl Zeroize for Token {
    fn zeroize(&mut self) {
        self.0.zeroize();
    }
}

impl Drop for Token {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl ZeroizeOnDrop for Token {}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<token>")
    }
}

/// The client's `WORLD_LOGIN` nonce, kept to check the map-data connection. Wiped on drop,
/// compared in constant time, never printed.
pub(crate) struct Nonce([u8; 8]);

impl Nonce {
    pub(crate) fn new(value: i64) -> Self {
        Self(value.to_le_bytes())
    }

    pub(crate) fn matches(&self, presented: i64) -> bool {
        let mut presented = presented.to_le_bytes();
        let equal = constant_time_eq(&self.0, &presented);
        presented.zeroize();
        equal
    }
}

impl Drop for Nonce {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl ZeroizeOnDrop for Nonce {}

impl fmt::Debug for Nonce {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<nonce>")
    }
}

/// Byte-wise equality whose running time depends only on the length.
pub(crate) fn constant_time_eq<const N: usize>(a: &[u8; N], b: &[u8; N]) -> bool {
    let mut difference = 0u8;
    for (x, y) in a.iter().zip(b) {
        difference |= x ^ y;
    }
    std::hint::black_box(difference) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_positive_and_in_range() {
        for _ in 0..64 {
            let token = Token::positive_i63().unwrap();
            assert!(token.as_i64() > 0);
            let token = Token::positive_i31().unwrap();
            assert!(token.as_i64() > 0 && token.as_i64() <= i64::from(i32::MAX));
            let token = Token::in_range(crate::protocol::RESP2_TOKEN_MIN).unwrap();
            assert!(token.as_u64() >= crate::protocol::RESP2_TOKEN_MIN);
            assert!(token.as_u64() < 1 << 63);
        }
    }

    #[test]
    fn matching_and_debug() {
        let token = Token::positive_i63().unwrap();
        let value = token.as_i64();
        assert!(token.matches(value));
        assert!(!token.matches(value ^ 1));
        assert!(!token.matches(-value));
        assert_eq!(format!("{token:?}"), "<token>");
        assert!(!format!("{token:?}").contains(&value.to_string()));

        let nonce = Nonce::new(-5);
        assert!(nonce.matches(-5));
        assert!(!nonce.matches(5));
        assert_eq!(format!("{nonce:?}"), "<nonce>");
    }

    #[test]
    fn constant_time_eq_compares_every_byte() {
        assert!(constant_time_eq(&[1, 2, 3], &[1, 2, 3]));
        assert!(!constant_time_eq(&[1, 2, 3], &[1, 2, 4]));
        assert!(!constant_time_eq(&[0, 2, 3], &[1, 2, 3]));
    }
}
