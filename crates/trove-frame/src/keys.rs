//! The game channel's AES-128 key and fixed IV (p1-frame-layer.md section 5).
//!
//! No key material lives in this crate. The values come from `secrets/framing-p1.yaml`
//! (git-ignored) or are read at runtime from the user's own client install; callers hand the
//! bytes to [`FramingKeys::new`] or [`FramingKeys::from_hex`].

use std::fmt;

use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

/// Length in bytes of the AES-128 key, and of the IV.
pub const KEY_LEN: usize = 16;

/// The AES-128 key and the fixed IV that seeds every direction of every connection.
///
/// `Debug` is redacted, the bytes are wiped when the value is dropped, and there is no public
/// accessor: the bytes only ever reach the cipher.
#[derive(Clone)]
pub struct FramingKeys {
    key: [u8; KEY_LEN],
    iv: [u8; KEY_LEN],
}

impl FramingKeys {
    /// Wraps a key and IV.
    #[must_use]
    pub fn new(key: [u8; KEY_LEN], iv: [u8; KEY_LEN]) -> Self {
        Self { key, iv }
    }

    /// Parses the `key_hex` and `iv_hex` strings of `secrets/framing-p1.yaml`: 32 hexadecimal
    /// digits each, surrounding whitespace ignored.
    ///
    /// # Errors
    ///
    /// [`KeyMaterialError`] naming the field; the message never contains the input.
    pub fn from_hex(key_hex: &str, iv_hex: &str) -> Result<Self, KeyMaterialError> {
        Ok(Self::new(
            decode_hex16(key_hex, "key")?,
            decode_hex16(iv_hex, "iv")?,
        ))
    }

    pub(crate) fn key(&self) -> &[u8; KEY_LEN] {
        &self.key
    }

    pub(crate) fn iv(&self) -> &[u8; KEY_LEN] {
        &self.iv
    }
}

impl fmt::Debug for FramingKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FramingKeys { key: <redacted>, iv: <redacted> }")
    }
}

impl Drop for FramingKeys {
    fn drop(&mut self) {
        self.key.zeroize();
        self.iv.zeroize();
    }
}

impl ZeroizeOnDrop for FramingKeys {}

/// A key or IV string that is not exactly 32 hexadecimal digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{field} must be exactly 32 hexadecimal digits")]
pub struct KeyMaterialError {
    field: &'static str,
}

impl KeyMaterialError {
    /// Which value was malformed: `"key"` or `"iv"`.
    #[must_use]
    pub fn field(&self) -> &'static str {
        self.field
    }
}

fn decode_hex16(text: &str, field: &'static str) -> Result<[u8; KEY_LEN], KeyMaterialError> {
    let error = KeyMaterialError { field };
    let digits = text.trim().as_bytes();
    if digits.len() != 2 * KEY_LEN {
        return Err(error);
    }
    let mut out = Zeroizing::new([0u8; KEY_LEN]);
    let (pairs, _) = digits.as_chunks::<2>();
    for (byte, &[high, low]) in out.iter_mut().zip(pairs) {
        let (Some(high), Some(low)) = (nibble(high), nibble(low)) else {
            return Err(error);
        };
        *byte = high << 4 | low;
    }
    Ok(*out)
}

fn nibble(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        b'A'..=b'F' => Some(digit - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_is_redacted() {
        let keys = FramingKeys::new([0xab; 16], [0xcd; 16]);
        let shown = format!("{keys:?} {:?}", keys.clone());
        assert!(shown.contains("<redacted>"));
        for needle in ["ab", "AB", "171", "cd", "CD", "205"] {
            assert!(!shown.contains(needle), "{needle} leaked");
        }
    }

    #[test]
    fn hex_parsing() {
        let keys = FramingKeys::from_hex(
            " 000102030405060708090a0b0c0d0e0f\n",
            "F0E1D2C3B4A5968778695A4B3C2D1E0F",
        )
        .unwrap();
        assert_eq!(keys.key(), &core::array::from_fn(|i| i as u8));
        assert_eq!(
            keys.iv(),
            &[
                0xf0, 0xe1, 0xd2, 0xc3, 0xb4, 0xa5, 0x96, 0x87, 0x78, 0x69, 0x5a, 0x4b, 0x3c, 0x2d,
                0x1e, 0x0f
            ]
        );
    }

    #[test]
    fn malformed_hex_is_rejected_without_echoing_it() {
        let good = "00112233445566778899aabbccddeeff";
        for (key, iv, field) in [
            ("00112233445566778899aabbccddeef", good, "key"),
            ("00112233445566778899aabbccddeeff00", good, "key"),
            ("0011223344556677 899aabbccddeeff", good, "key"),
            (good, "g0112233445566778899aabbccddeeff", "iv"),
            (good, "", "iv"),
        ] {
            let err = FramingKeys::from_hex(key, iv).unwrap_err();
            assert_eq!(err.field(), field);
            let shown = format!("{err} {err:?}");
            assert!(!shown.contains("0011"), "input leaked: {field}");
            assert!(!shown.contains("g011"), "input leaked: {field}");
        }
    }
}
