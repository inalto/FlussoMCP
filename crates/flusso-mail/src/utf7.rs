//! Modified UTF-7 (RFC 3501 section 5.1.3) used for IMAP mailbox names.

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+,";

fn b64_value(c: u8) -> Option<u8> {
    match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b',' => Some(63),
        _ => None,
    }
}

fn flush_utf16(out: &mut String, units: &mut Vec<u16>) {
    if units.is_empty() {
        return;
    }
    let mut bytes = Vec::with_capacity(units.len() * 2);
    for u in units.drain(..) {
        bytes.extend_from_slice(&u.to_be_bytes());
    }
    out.push('&');
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        let chars = match chunk.len() {
            1 => 2,
            2 => 3,
            _ => 4,
        };
        for i in 0..chars {
            out.push(B64[((n >> (18 - 6 * i)) & 0x3f) as usize] as char);
        }
    }
    out.push('-');
}

/// Encodes a UTF-8 mailbox name as modified UTF-7.
pub fn encode(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut pending: Vec<u16> = Vec::new();
    for ch in name.chars() {
        if ('\u{20}'..='\u{7e}').contains(&ch) {
            flush_utf16(&mut out, &mut pending);
            if ch == '&' {
                out.push_str("&-");
            } else {
                out.push(ch);
            }
        } else {
            let mut buf = [0u16; 2];
            pending.extend_from_slice(ch.encode_utf16(&mut buf));
        }
    }
    flush_utf16(&mut out, &mut pending);
    out
}

/// Decodes a modified UTF-7 mailbox name. Malformed sequences are kept verbatim.
pub fn decode(name: &str) -> String {
    if !name.contains('&') {
        return name.to_string();
    }
    let mut out = String::with_capacity(name.len());
    let mut rest = name;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        let Some(end) = after.find('-') else {
            out.push_str(&rest[pos..]);
            return out;
        };
        let body = &after[..end];
        if body.is_empty() {
            out.push('&');
        } else if let Some(decoded) = decode_chunk(body) {
            out.push_str(&decoded);
        } else {
            out.push_str(&rest[pos..pos + end + 2]);
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

fn decode_chunk(body: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(body.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    for c in body.bytes() {
        acc = (acc << 6) | b64_value(c)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push(((acc >> bits) & 0xff) as u8);
        }
    }
    if bytes.len() % 2 != 0 {
        return None;
    }
    let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|p| u16::from_be_bytes(*p)).collect();
    String::from_utf16(&units).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_is_unchanged_except_ampersand() {
        assert_eq!(encode("INBOX/Work"), "INBOX/Work");
        assert_eq!(encode("R&D"), "R&-D");
        assert_eq!(decode("R&-D"), "R&D");
    }

    #[test]
    fn round_trips_non_ascii() {
        for name in ["Posta inviata", "Entwürfe", "日本語", "Café & Bar/Été", "emoji 😀 box"] {
            assert_eq!(decode(&encode(name)), name);
        }
        assert_eq!(encode("Entwürfe"), "Entw&APw-rfe");
        assert_eq!(decode("&AOk-t&AOk-"), "été");
    }

    #[test]
    fn malformed_is_kept() {
        assert_eq!(decode("a&b"), "a&b");
        assert_eq!(decode("a&!!!-b"), "a&!!!-b");
    }
}
