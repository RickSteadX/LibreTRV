//! Invite and setup codes as an admin hands them out, made to be typed in the game's name box:
//! that box takes at most 19 characters of `A-Za-z0-9_` (FACT, 103-457: the name prompt
//! `FUN_1400fbe70` sets `SET_RESTRICTION` "A-Za-z0-9_" and `SET_MAX_INPUT_SIZE` 19). A code is
//! [`CODE_CHARS`] characters of [`ALPHABET`], digits and capitals without the ones read alike
//! (0 O, 1 I L, U V), some 48 random bits, shown as two groups of five (`7KQ2M-9XD4R`). A typed
//! code is read without regard to case, dashes, spaces or underscores, and stored and looked up
//! only as the SHA-256 of that reading ([`libretrv_store::auth::digest`]). The 16-character
//! Crockford codes of the first build still read ([`read`]).
//!
//! A redeem code, typed after `/redeem`, is made the same way or chosen by its admin (a word, as the
//! official codes were); it reads as its letters and digits in upper case, dashes, spaces and
//! underscores aside ([`redeem_digest`]), so a made one reads as [`read`] reads it.

use zeroize::Zeroizing;

use crate::token::{RandomError, fill_random};

/// The characters of a code: no 0, 1, I, L, O, U or V.
const ALPHABET: &[u8; 29] = b"23456789ABCDEFGHJKMNPQRSTWXYZ";

/// Characters in a code, without its dash.
pub(crate) const CODE_CHARS: usize = 10;

/// Crockford's base32, the first build's alphabet ([`read_first_build`]).
const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Characters in a first-build code.
const CROCKFORD_CHARS: usize = 16;

/// A fresh code, its two halves joined by a dash.
pub(crate) fn new_code() -> Result<String, RandomError> {
    // Bytes at or past the last whole multiple of the alphabet are drawn again, so each
    // character is uniform.
    let limit = 256 - 256 % ALPHABET.len();
    let mut code = String::with_capacity(CODE_CHARS + 1);
    let mut bytes = Zeroizing::new([0u8; 32]);
    while code.len() < CODE_CHARS + 1 {
        fill_random(bytes.as_mut())?;
        for byte in bytes.iter().map(|&byte| usize::from(byte)) {
            if byte >= limit || code.len() == CODE_CHARS + 1 {
                continue;
            }
            if code.len() == CODE_CHARS / 2 {
                code.push('-');
            }
            code.push(char::from(ALPHABET[byte % ALPHABET.len()]));
        }
    }
    Ok(code)
}

/// The code a player typed, read as [`new_code`] writes it; `None` when it cannot be one.
pub(crate) fn read(typed: &str) -> Option<String> {
    let code: String = typed
        .chars()
        .filter(|c| !matches!(c, '-' | ' ' | '_'))
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let ours = code.len() == CODE_CHARS && code.bytes().all(|b| ALPHABET.contains(&b));
    if ours {
        Some(code)
    } else {
        read_first_build(&code)
    }
}

/// A first-build code (16 characters of Crockford's base32, O read as 0 and I or L as 1).
fn read_first_build(code: &str) -> Option<String> {
    let read: String = code
        .chars()
        .map(|c| match c {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        })
        .collect();
    let fits = read.len() == CROCKFORD_CHARS && read.bytes().all(|b| CROCKFORD.contains(&b));
    fits.then_some(read)
}

/// The stored digest of a redeem code as typed or chosen
/// (`libretrv_admin::operations::redeem_code_text`); `None` when it cannot be one.
pub(crate) fn redeem_digest(typed: &str) -> Option<[u8; 32]> {
    let text = libretrv_admin::operations::redeem_code_text(typed)?;
    Some(libretrv_store::auth::digest(&text))
}

/// The stored digest of a typed code ([`read`]).
pub(crate) fn digest(typed: &str) -> Option<[u8; 32]> {
    read(typed).map(|code| libretrv_store::auth::digest(&code))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_fits_the_name_box_and_reads_back_as_typed_there() {
        for _ in 0..64 {
            let code = new_code().unwrap();
            // What the box keeps of it: letters, digits and underscores, 19 at most (FACT).
            let typed: String = code.chars().filter(char::is_ascii_alphanumeric).collect();
            assert!(typed.len() <= 19, "{code}");
            assert!(
                !typed.contains(['0', '1', 'I', 'L', 'O', 'U', 'V']),
                "{code}"
            );
            assert_eq!(digest(&typed.to_lowercase()), digest(&code));
            // Typed after `/redeem`, it reads the same.
            assert_eq!(redeem_digest(&typed.to_lowercase()), digest(&code));
        }
        // A first-build code still reads, an L typed for its 1.
        assert_eq!(digest("7KQ2-M9XD-4RTV-8WZ1"), digest("7kq2m9xd4rtv8wzl"),);
        assert_eq!(digest("ABCDE-0BCDE"), None, "a 0 is no character of a code");
    }
}
