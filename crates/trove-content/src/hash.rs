// Ported from AallynReed/BetterTroveTools (P4), https://github.com/AallynReed/BetterTroveTools,
// commit 2f9e1a853dc3392aca22ee8a6c75b05c16f340fb, MIT License, Copyright (c) 2026-Present Aallyn Reed:
// utils/kiwi_blueprint/troveio.py (calculate_hash; same as utils/functions.py). See THIRD_PARTY_NOTICES.md.
// Algorithm and test vectors from docs/research/p4-content-formats.md §0.3.

//! The Trove checksum: the hash field of `index.tfi` records (and of `.tmod` file tables).
//!
//! A 32-bit FNV-1a variant: whole little-endian `u32` words are folded with `h = (h ^ w) * P`, and
//! the 1 to 3 trailing bytes are folded once as a big-endian value built from sign-extended bytes.
//! Locally it matches the stored hash of all 142,210 archive entries of build 103-455.

/// FNV-1a 32-bit offset basis (2166136261).
pub const FNV_OFFSET_BASIS: u32 = 0x811C_9DC5;
/// FNV-1a 32-bit prime (16777619).
pub const FNV_PRIME: u32 = 0x0100_0193;

/// Computes the Trove checksum of `data`.
pub fn trove_hash(data: &[u8]) -> u32 {
    let (words, tail) = data.as_chunks::<4>();
    let mut h = FNV_OFFSET_BASIS;
    for word in words {
        h = (h ^ u32::from_le_bytes(*word)).wrapping_mul(FNV_PRIME);
    }
    if tail.is_empty() {
        return h;
    }
    // Do not "simplify" (P4 troveio.py:5-6): each tail byte is sign-extended before it is ORed in,
    // so a byte >= 0x80 sets every bit above it, including bits of the bytes folded before it.
    let folded = tail
        .iter()
        .fold(0u32, |acc, &b| (acc << 8) | (i32::from(b as i8) as u32));
    (h ^ folded).wrapping_mul(FNV_PRIME)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doc_vectors() {
        // docs/research/p4-content-formats.md §0.3, LOCAL test vectors.
        let cases: &[(&[u8], u32)] = &[
            (b"", 0x811c_9dc5),
            (&[0x61], 0xe40c_292c),
            (&[0x80], 0x04f3_b29f),
            (&[0x61, 0x62], 0xe7a1_bae5),
            (&[0xff, 0x01], 0x83f4_7a8c),
            (&[0x61, 0x62, 0x63], 0x7f59_7252),
            (&[0x01, 0x80, 0xff], 0xf9f3_a14e),
            (&[0x61, 0x62, 0x63, 0x64], 0xec7f_6f2c),
            (&[0x61, 0x62, 0x63, 0x64, 0x65], 0x959c_2feb),
            (b"kiwib", 0x223d_ad18),
        ];
        for &(input, expected) in cases {
            assert_eq!(trove_hash(input), expected, "input {input:02x?}");
        }
    }
}
