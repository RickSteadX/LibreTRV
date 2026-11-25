// Ported from AallynReed/BetterTroveTools (P4), https://github.com/AallynReed/BetterTroveTools,
// commit 2f9e1a853dc3392aca22ee8a6c75b05c16f340fb, MIT License, Copyright (c) 2026-Present Aallyn Reed:
// utils/kiwi_blueprint/troveio.py (read_leb128, write_leb128), utils/archive_parser.py (_read_uleb),
// utils/binfab_reader.py (unzig) and utils/kiwi_blueprint/codec.py (svarint). See THIRD_PARTY_NOTICES.md.
// Behaviour as restated in docs/research/p4-content-formats.md §0.1-§0.2.

//! Varint primitives shared by every format: unsigned LEB128 (`uleb`), zigzag, and the blueprint
//! `svarint` (a 32-bit uleb, then zigzag).
//!
//! Unlike P4, values are read into `u64`, at most ten bytes are accepted, and fields that are 32-bit
//! by format are converted with an overflow error instead of P4's silent 32-bit mask (doc §0.1).

use thiserror::Error;

/// Longest accepted LEB128 encoding: ten bytes carry 64 bits.
pub const MAX_ULEB_LEN: usize = 10;

/// Why a varint could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum VarintError {
    /// The input ended before a byte without the continuation bit.
    #[error("truncated varint")]
    Truncated,
    /// More than ten bytes, or a tenth byte carrying bits above bit 63.
    #[error("varint longer than 64 bits")]
    TooLong,
    /// The value does not fit the 32-bit field it encodes.
    #[error("varint value {0} does not fit in 32 bits")]
    Overflow32(u64),
}

/// Decodes an unsigned LEB128 value at the start of `buf`.
///
/// Returns the value and the number of bytes it occupied.
pub fn read_uleb(buf: &[u8]) -> Result<(u64, usize), VarintError> {
    let mut value = 0u64;
    for (i, &byte) in buf.iter().take(MAX_ULEB_LEN).enumerate() {
        let bits = u64::from(byte & 0x7F);
        if i == MAX_ULEB_LEN - 1 && (byte >= 0x80 || bits > 1) {
            return Err(VarintError::TooLong);
        }
        value |= bits << (7 * i);
        if byte < 0x80 {
            return Ok((value, i + 1));
        }
    }
    Err(VarintError::Truncated)
}

/// Decodes a uleb that encodes a 32-bit field, failing on values above `u32::MAX`.
pub fn read_uleb32(buf: &[u8]) -> Result<(u32, usize), VarintError> {
    let (value, len) = read_uleb(buf)?;
    let value = u32::try_from(value).map_err(|_| VarintError::Overflow32(value))?;
    Ok((value, len))
}

/// Appends the LEB128 encoding of `value` to `out`.
pub fn write_uleb(mut value: u64, out: &mut Vec<u8>) {
    loop {
        let low = (value & 0x7F) as u8;
        value >>= 7;
        if value == 0 {
            out.push(low);
            return;
        }
        out.push(low | 0x80);
    }
}

/// The length of the shortest LEB128 encoding of `value`, the one [`write_uleb`] writes.
pub fn uleb_len(value: u64) -> usize {
    (64 - value.leading_zeros() as usize).max(1).div_ceil(7)
}

/// Zigzag decoding: 0, 1, 2, 3, 4 map to 0, -1, 1, -2, 2.
pub fn unzigzag(value: u64) -> i64 {
    ((value >> 1) as i64) ^ -((value & 1) as i64)
}

/// 32-bit zigzag decoding, as used by the blueprint `svarint`.
pub fn unzigzag32(value: u32) -> i32 {
    ((value >> 1) as i32) ^ -((value & 1) as i32)
}

/// Zigzag encoding, the inverse of [`unzigzag`].
pub fn zigzag(value: i64) -> u64 {
    ((value << 1) ^ (value >> 63)) as u64
}

/// 32-bit zigzag encoding, the inverse of [`unzigzag32`].
pub fn zigzag32(value: i32) -> u32 {
    ((value << 1) ^ (value >> 31)) as u32
}

/// Decodes a blueprint `svarint`: a uleb that must fit in 32 bits, then 32-bit zigzag.
pub fn read_svarint32(buf: &[u8]) -> Result<(i32, usize), VarintError> {
    let (value, len) = read_uleb32(buf)?;
    Ok((unzigzag32(value), len))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uleb_vectors() {
        let cases: &[(&[u8], u64, usize)] = &[
            (&[0x00], 0, 1),
            (&[0x7F], 127, 1),
            (&[0x80, 0x01], 128, 2),
            (&[0xAE, 0xC9, 0x02], 42_158, 3),
            (&[0xFF, 0xFF, 0xFF, 0xFF, 0x0F], 0xFFFF_FFFF, 5),
            (&[0x05, 0xFF], 5, 1),
            (
                &[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x01],
                u64::MAX,
                10,
            ),
        ];
        for &(bytes, value, len) in cases {
            assert_eq!(read_uleb(bytes), Ok((value, len)), "{bytes:02x?}");
            let mut encoded = Vec::new();
            write_uleb(value, &mut encoded);
            assert_eq!(encoded, &bytes[..len]);
            assert_eq!(uleb_len(value), len);
        }
        // A non-minimal encoding reads, but is longer than the shortest one.
        assert_eq!(read_uleb(&[0x80, 0x00]), Ok((0, 2)));
        assert_eq!(uleb_len(0), 1);
        assert_eq!(uleb_len(1 << 63), 10);
    }

    #[test]
    fn uleb_errors() {
        assert_eq!(read_uleb(&[]), Err(VarintError::Truncated));
        assert_eq!(read_uleb(&[0x80, 0x80]), Err(VarintError::Truncated));
        // Eleven bytes, and a tenth byte with bits above bit 63.
        assert_eq!(read_uleb(&[0x80; 11]), Err(VarintError::TooLong));
        let mut wide = [0xFF; 10];
        wide[9] = 0x02;
        assert_eq!(read_uleb(&wide), Err(VarintError::TooLong));
        assert_eq!(
            read_uleb32(&[0x80, 0x80, 0x80, 0x80, 0x10]),
            Err(VarintError::Overflow32(1 << 32))
        );
    }

    #[test]
    fn zigzag_round_trip() {
        for (encoded, decoded) in [
            (0u64, 0i64),
            (1, -1),
            (2, 1),
            (3, -2),
            (4, 2),
            (u64::MAX, i64::MIN),
        ] {
            assert_eq!(unzigzag(encoded), decoded);
            assert_eq!(zigzag(decoded), encoded);
        }
        for v in [0i32, -1, 1, -114, 113, i32::MIN, i32::MAX] {
            assert_eq!(unzigzag32(zigzag32(v)), v);
        }
        assert_eq!(read_svarint32(&[0xE3, 0x01]), Ok((-114, 2)));
        assert_eq!(read_svarint32(&[0xE2, 0x01]), Ok((113, 2)));
    }
}
