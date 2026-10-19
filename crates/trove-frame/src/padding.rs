//! ANSI X9.23-style padding to the 16-byte block (p1-frame-layer.md section 3).
//!
//! `pad16(p)` appends `n - 1` zero bytes and then the byte `n`, where `n = 16 - len(p) % 16`.
//! So `n` is 1 to 16 and never 0: already aligned input gets a whole extra block, and the empty
//! input becomes 15 zero bytes and `0x10` (the "empty lead" frame body).

use crate::header::BLOCK;

/// Why a decrypted body does not end in valid padding. Carries no plaintext bytes, not even the
/// offending pad byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
pub enum PaddingError {
    /// There is no byte to read the pad length from.
    #[error("the body is empty")]
    Empty,
    /// The last byte is 0, above 16, or longer than the body.
    #[error("the pad length byte is outside 1..=16 or longer than the body")]
    BadLength,
    /// One of the `n - 1` fill bytes before the last byte is not zero.
    #[error("a fill byte is not zero")]
    NonZeroFill,
}

/// Length of `pad16(p)` for a `len`-byte `p`: the next multiple of 16 strictly above `len`.
///
/// Saturates instead of overflowing; no real buffer is long enough for that to matter.
#[must_use]
pub const fn padded_len(len: usize) -> usize {
    (len - len % BLOCK).saturating_add(BLOCK)
}

/// The padding for a `len`-byte input: the first `n` bytes of the returned block, and `n`.
pub(crate) fn padding_for(len: usize) -> ([u8; BLOCK], usize) {
    let n = BLOCK - len % BLOCK;
    let mut block = [0u8; BLOCK];
    // n is 1..=16, so the index is in range and the value fits a byte.
    block[n - 1] = n as u8;
    (block, n)
}

/// Pads `payload` to a multiple of 16 bytes, always adding 1 to 16 bytes.
#[must_use]
pub fn pad16(payload: &[u8]) -> Vec<u8> {
    let (pad, n) = padding_for(payload.len());
    let mut out = Vec::with_capacity(payload.len() + n);
    out.extend_from_slice(payload);
    out.extend_from_slice(&pad[..n]);
    out
}

/// Removes padding added by [`pad16`], checking it strictly.
///
/// The last byte `n` must be in 1..=16 and at most the buffer length, and the `n - 1` bytes
/// before it must be zero. P1 returned the buffer unchanged on any violation; this crate does
/// not port that. Block alignment is not checked here (the receiver checks the body length).
///
/// # Errors
///
/// A [`PaddingError`] naming the violated rule.
pub fn unpad16_strict(padded: &[u8]) -> Result<&[u8], PaddingError> {
    let kept = unpadded_len(padded)?;
    Ok(&padded[..kept])
}

/// The length of the data before valid padding; see [`unpad16_strict`].
pub(crate) fn unpadded_len(padded: &[u8]) -> Result<usize, PaddingError> {
    let (&last, before_last) = padded.split_last().ok_or(PaddingError::Empty)?;
    let n = usize::from(last);
    if n == 0 || n > BLOCK || n > padded.len() {
        return Err(PaddingError::BadLength);
    }
    let kept = padded.len() - n;
    if before_last[kept..].iter().any(|&byte| byte != 0) {
        return Err(PaddingError::NonZeroFill);
    }
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(len: usize) -> Vec<u8> {
        // Non-zero bytes ending in values that would look like padding, to catch off-by-ones.
        (0..len).map(|i| (i % 16) as u8 + 1).collect()
    }

    #[test]
    fn table_from_the_spec() {
        // p1-frame-layer.md section 3: len(p), n, padded length.
        for (len, n, padded) in [
            (0, 16, 16),
            (1, 15, 16),
            (15, 1, 16),
            (16, 16, 32),
            (17, 15, 32),
            (29, 3, 32),
            (31, 1, 32),
            (32, 16, 48),
        ] {
            assert_eq!(padded_len(len), padded, "len {len}");
            let out = pad16(&sample(len));
            assert_eq!(out.len(), padded, "len {len}");
            assert_eq!(usize::from(out[padded - 1]), n, "len {len}");
        }
    }

    #[test]
    fn pad_and_unpad_every_length_up_to_48() {
        for len in 0..=48 {
            let payload = sample(len);
            let padded = pad16(&payload);
            let n = BLOCK - len % BLOCK;
            assert_eq!(padded.len(), len + n, "len {len}");
            assert_eq!(padded.len() % BLOCK, 0, "len {len}");
            assert_eq!(&padded[..len], &payload[..], "len {len}");
            assert!(
                padded[len..padded.len() - 1].iter().all(|&b| b == 0),
                "len {len}"
            );
            assert_eq!(usize::from(padded[padded.len() - 1]), n, "len {len}");
            assert_eq!(unpad16_strict(&padded), Ok(&payload[..]), "len {len}");
        }
    }

    #[test]
    fn empty_input_becomes_the_empty_lead_block() {
        let mut lead = [0u8; 16];
        lead[15] = 0x10;
        assert_eq!(pad16(&[]), lead);
        assert_eq!(unpad16_strict(&lead), Ok(&[][..]));
    }

    #[test]
    fn malformed_paddings_are_rejected() {
        assert_eq!(unpad16_strict(&[]), Err(PaddingError::Empty));

        // Pad length 0.
        let mut block = [0u8; 16];
        assert_eq!(unpad16_strict(&block), Err(PaddingError::BadLength));
        // Pad length 17 and 255, even with enough zero bytes before them.
        let mut long = [0u8; 32];
        long[31] = 17;
        assert_eq!(unpad16_strict(&long), Err(PaddingError::BadLength));
        long[31] = 0xff;
        assert_eq!(unpad16_strict(&long), Err(PaddingError::BadLength));
        // Pad length longer than the buffer.
        assert_eq!(unpad16_strict(&[0, 0, 5]), Err(PaddingError::BadLength));
        assert_eq!(unpad16_strict(&[2]), Err(PaddingError::BadLength));

        // Every fill position of a full pad block, one at a time.
        block[15] = 16;
        for i in 0..15 {
            let mut bad = block;
            bad[i] = 0x01;
            assert_eq!(
                unpad16_strict(&bad),
                Err(PaddingError::NonZeroFill),
                "fill {i}"
            );
        }
        // A short pad whose first fill byte is set.
        assert_eq!(
            unpad16_strict(&[9, 9, 1, 0, 3]),
            Err(PaddingError::NonZeroFill)
        );
    }

    #[test]
    fn edge_paddings_that_are_valid() {
        // n = 1 has no fill bytes to check.
        assert_eq!(unpad16_strict(&[0xff, 0x01]), Ok(&[0xff][..]));
        assert_eq!(unpad16_strict(&[0x01]), Ok(&[][..]));
        // Bytes before the pad are not inspected, even when they are zero.
        assert_eq!(unpad16_strict(&[0, 0, 0, 2]), Ok(&[0, 0][..]));
    }
}
