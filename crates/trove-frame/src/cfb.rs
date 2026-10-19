//! AES-128-CFB128 with OpenSSL streaming semantics (p1-frame-layer.md section 3).
//!
//! Each direction is one continuous CFB stream over the concatenation of its frame bodies; the
//! clear-text headers are not part of it. `cfb-mode`'s buffered types keep the feedback
//! register and the position inside the current keystream block across calls, as OpenSSL's EVP
//! CFB128 (the cipher the client uses, NID 421) does. For 16-aligned bodies this equals P1's
//! partial-block rule; for unaligned ones only the OpenSSL behaviour is ported.

use aes::Aes128;
use cfb_mode::{BufDecryptor, BufEncryptor};
use cipher::KeyIvInit;

use crate::keys::KEY_LEN;

/// The encrypting side of one direction.
pub(crate) struct CfbEncryptor(BufEncryptor<Aes128>);

impl CfbEncryptor {
    pub(crate) fn new(key: &[u8; KEY_LEN], register: &[u8; KEY_LEN]) -> Self {
        Self(BufEncryptor::new(key.into(), register.into()))
    }

    /// Encrypts `buf` in place, continuing the stream.
    pub(crate) fn encrypt(&mut self, buf: &mut [u8]) {
        self.0.encrypt(buf);
    }
}

/// The decrypting side of one direction.
pub(crate) struct CfbDecryptor(BufDecryptor<Aes128>);

impl CfbDecryptor {
    pub(crate) fn new(key: &[u8; KEY_LEN], register: &[u8; KEY_LEN]) -> Self {
        Self(BufDecryptor::new(key.into(), register.into()))
    }

    /// Decrypts `buf` in place, continuing the stream.
    pub(crate) fn decrypt(&mut self, buf: &mut [u8]) {
        self.0.decrypt(buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{assert_bytes_eq, hex, load_keys, load_vectors};

    fn encrypt_in_parts(key: &[u8; 16], iv: &[u8; 16], data: &[u8], parts: &[usize]) -> Vec<u8> {
        let mut out = data.to_vec();
        let mut enc = CfbEncryptor::new(key, iv);
        let mut rest = &mut out[..];
        for &part in parts {
            let (head, tail) = rest.split_at_mut(part);
            enc.encrypt(head);
            rest = tail;
        }
        enc.encrypt(rest);
        out
    }

    #[test]
    fn nist_sp800_38a_cfb128_aes128() {
        // NIST SP 800-38A, F.3.13 CFB128-AES128.Encrypt (public test key, not game material).
        let key: [u8; 16] = hex("2b7e151628aed2a6abf7158809cf4f3c").try_into().unwrap();
        let iv: [u8; 16] = hex("000102030405060708090a0b0c0d0e0f").try_into().unwrap();
        let plain = hex(concat!(
            "6bc1bee22e409f96e93d7e117393172a",
            "ae2d8a571e03ac9c9eb76fac45af8e51",
            "30c81c46a35ce411e5fbc1191a0a52ef",
            "f69f2445df4f9b17ad2b417be66c3710"
        ));
        let cipher = hex(concat!(
            "3b3fd92eb72dad20333449f8e83cfb4a",
            "c8a64537a0b3a93fcde3cdad9f1ce58b",
            "26751f67a3cbb140b1808cf187a4f4df",
            "c04b05357c5d1c0eeac4c66f9ff7f2e6"
        ));
        for parts in [&[][..], &[16, 16, 16], &[1, 30, 2], &[64]] {
            assert_bytes_eq(
                "encrypt",
                &encrypt_in_parts(&key, &iv, &plain, parts),
                &cipher,
            );
        }
        let mut buf = cipher.clone();
        let mut dec = CfbDecryptor::new(&key, &iv);
        let (a, b) = buf.split_at_mut(7);
        dec.decrypt(a);
        dec.decrypt(b);
        assert_bytes_eq("decrypt", &buf, &plain);
    }

    #[test]
    fn any_split_gives_the_one_shot_stream() {
        let key = [0x5a; 16];
        let iv = core::array::from_fn(|i| i as u8);
        let data: Vec<u8> = (0..100u8).collect();
        let whole = encrypt_in_parts(&key, &iv, &data, &[]);
        for parts in [&[20, 12][..], &[0, 0, 5], &[15, 1, 16, 33], &[99]] {
            assert_bytes_eq("split", &encrypt_in_parts(&key, &iv, &data, parts), &whole);
        }
    }

    #[test]
    fn known_answers_from_the_vectors_file() {
        let test = "cfb::known_answers_from_the_vectors_file";
        let (Some(keys), Some(vectors)) = (load_keys(test), load_vectors(test)) else {
            return;
        };

        // P1's self-test: one block encrypted from an explicit register (its "nonce").
        let kat = vectors
            .vector("p1_selftest_kat")
            .selftest
            .as_ref()
            .expect("p1_selftest_kat has a selftest block");
        let nonce: [u8; 16] = hex(&kat.nonce_hex).try_into().unwrap();
        let mut block = hex(&kat.plain_hex);
        CfbEncryptor::new(&keys.key, &nonce).encrypt(&mut block);
        assert_bytes_eq("p1 selftest", &block, &hex(&kat.expect_hex));

        // OpenSSL streaming semantics, not P1's partial-block rule.
        let info = vectors.vector("info_unaligned_cfb_semantics");
        let plain = hex(info.plaintext_hex.as_deref().expect("plaintext_hex"));
        let openssl = hex(info.openssl_streaming_hex.as_deref().expect("openssl hex"));
        let p1 = hex(info.p1_partial_block_hex.as_deref().expect("p1 hex"));
        assert_eq!(info.split, [20, 12]);
        assert_eq!(info.split.iter().sum::<usize>(), plain.len());
        let ours = encrypt_in_parts(&keys.key, &keys.iv, &plain, &info.split[..1]);
        assert_bytes_eq("openssl streaming", &ours, &openssl);
        assert!(ours != p1, "must not follow P1's partial-block rule");

        let mut back = ours;
        let mut dec = CfbDecryptor::new(&keys.key, &keys.iv);
        let (a, b) = back.split_at_mut(info.split[0]);
        dec.decrypt(a);
        dec.decrypt(b);
        assert_bytes_eq("streaming decrypt", &back, &plain);
    }
}
