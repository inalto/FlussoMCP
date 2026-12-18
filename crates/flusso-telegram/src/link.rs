//! One-time link codes and callback nonces (DESIGN.md sections 11.5 and 11.6).

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use flusso_core::Timestamp;
use subtle::ConstantTimeEq;

/// 32 symbols without look-alikes (no 0/O, 1/I): 5 bits each.
pub const LINK_ALPHABET: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
/// 8 symbols = 40 bits; safe only together with expiry, single use and the attempt limit.
pub const LINK_CODE_LEN: usize = 8;
/// Wrong codes one Telegram account may send before it is ignored for the life of the code.
/// The limit is per sender: a stranger who knows the bot's username must not be able to cancel
/// the owner's code by sending rubbish.
pub const MAX_SENDER_ATTEMPTS: u32 = 3;
/// Wrong codes accepted from everybody together before the code is cancelled. With 40 bits and
/// ten minutes of validity, fifty guesses are still nothing.
pub const MAX_LINK_ATTEMPTS: u32 = 50;

const NONCE_BYTES: usize = 16;
const NONCE_CHARS: usize = 22;

/// The code being waited for. It lives only in memory: never on disk, never in a backup.
#[derive(Debug, Clone)]
pub(crate) struct LinkCode {
    pub code: String,
    pub expires_at: Timestamp,
    /// Wrong codes counted so far, from everybody.
    pub attempts: u32,
    /// Wrong codes per Telegram user id.
    pub wrong_by: std::collections::HashMap<i64, u32>,
}

/// A fresh link code from the thread CSPRNG (32 symbols: `byte & 31` is unbiased).
pub(crate) fn new_code() -> String {
    let mut bytes = [0u8; LINK_CODE_LEN];
    rand::fill(&mut bytes[..]);
    bytes.iter().map(|b| LINK_ALPHABET[usize::from(b & 31)] as char).collect()
}

/// What the user typed, as comparable text: upper case, spaces and dashes removed.
pub fn normalize_code(input: &str) -> String {
    input.chars().filter(|c| !c.is_whitespace() && *c != '-').flat_map(char::to_uppercase).collect()
}

/// Constant-time comparison of a typed code with the expected one.
pub(crate) fn code_matches(expected: &str, input: &str) -> bool {
    let typed = normalize_code(input);
    typed.len() == expected.len() && bool::from(typed.as_bytes().ct_eq(expected.as_bytes()))
}

/// 16 random bytes in base64url: 22 characters, 128 bits.
pub(crate) fn new_nonce() -> String {
    let mut bytes = [0u8; NONCE_BYTES];
    rand::fill(&mut bytes[..]);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Splits a `callback_data` of the form `^[arcxo]:[A-Za-z0-9_-]{22}$` into operation and nonce.
pub fn parse_callback(data: &str) -> Option<(char, &str)> {
    let (op, nonce) = data.split_once(':')?;
    let mut chars = op.chars();
    let op = chars.next().filter(|c| matches!(c, 'a' | 'r' | 'c' | 'x' | 'o'))?;
    if chars.next().is_some() || nonce.len() != NONCE_CHARS {
        return None;
    }
    nonce.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-').then_some((op, nonce))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_use_the_alphabet_and_compare_leniently() {
        let code = new_code();
        assert_eq!(code.len(), LINK_CODE_LEN);
        assert!(code.bytes().all(|b| LINK_ALPHABET.contains(&b)));
        assert_ne!(new_code(), new_code());
        assert!(code_matches("ABCD2345", "abcd-2345"));
        assert!(code_matches("ABCD2345", " abcd 2345 "));
        assert!(!code_matches("ABCD2345", "ABCD2346"));
        assert!(!code_matches("ABCD2345", "ABCD234"));
        assert!(!code_matches("ABCD2345", ""));
    }

    #[test]
    fn nonces_and_callback_data() {
        let nonce = new_nonce();
        assert_eq!(nonce.len(), NONCE_CHARS);
        let data = format!("a:{nonce}");
        assert!(data.len() <= 64);
        assert_eq!(parse_callback(&data), Some(('a', nonce.as_str())));
        for bad in [
            "",
            "a",
            "a:",
            "z:AAAAAAAAAAAAAAAAAAAAAA",
            "aa:AAAAAAAAAAAAAAAAAAAAAA",
            "a:short",
            "a:AAAAAAAAAAAAAAAAAAAAA!",
        ] {
            assert_eq!(parse_callback(bad), None, "{bad}");
        }
        assert!(parse_callback(&format!("a:{nonce}x")).is_none());
    }
}
