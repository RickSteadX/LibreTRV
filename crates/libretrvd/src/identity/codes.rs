//! Invite and setup codes as an admin hands them out: 16 characters of Crockford's base32 (80
//! random bits) in four groups, `7KQ2-M9XD-...`. A typed code is read without regard to case,
//! dashes or spaces, with O as 0 and I or L as 1, and stored and looked up only as the SHA-256 of
//! that reading ([`libretrv_store::auth::digest`]).

use zeroize::Zeroizing;

use crate::token::{RandomError, fill_random};

/// Crockford's base32 alphabet: no I, L, O or U.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Characters in a code, without its dashes.
const CODE_CHARS: usize = 16;

/// A fresh code, grouped by four with dashes.
pub(crate) fn new_code() -> Result<String, RandomError> {
    let mut bytes = Zeroizing::new([0u8; CODE_CHARS]);
    fill_random(bytes.as_mut())?;
    let mut code = String::with_capacity(CODE_CHARS + 3);
    for (at, byte) in bytes.iter().enumerate() {
        if at > 0 && at % 4 == 0 {
            code.push('-');
        }
        code.push(char::from(ALPHABET[usize::from(byte & 31)]));
    }
    Ok(code)
}

/// The code a player typed, read as [`new_code`] writes it; `None` when it cannot be one.
pub(crate) fn read(typed: &str) -> Option<String> {
    let mut code = String::with_capacity(CODE_CHARS);
    for c in typed.chars().filter(|c| !matches!(c, '-' | ' ')) {
        let c = match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        };
        if !c.is_ascii() || !ALPHABET.contains(&(c as u8)) {
            return None;
        }
        code.push(c);
    }
    (code.len() == CODE_CHARS).then_some(code)
}

/// The stored digest of a typed code ([`read`]).
pub(crate) fn digest(typed: &str) -> Option<[u8; 32]> {
    read(typed).map(|code| libretrv_store::auth::digest(&code))
}
