//! The game channel's AES-128 key and fixed IV (p1-frame-layer.md section 5).
//!
//! No key material lives in this crate. The values come from `secrets/framing-p1.yaml`
//! (git-ignored) or are read at runtime from the user's own client install; callers hand the
//! bytes to [`FramingKeys::new`].

use std::fmt;

use zeroize::{Zeroize, ZeroizeOnDrop};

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
}
