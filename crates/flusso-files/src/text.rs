//! Text encoding detection.
//!
//! `files_read` hands text to the AI as UTF-8 (`FileContent::from_bytes` in core treats any
//! non UTF-8 data as binary). Many real files are UTF-16 (Windows tools) or legacy 8-bit
//! encodings (Windows-1252 / ISO-8859-x). [`normalize_text`] transcodes those to UTF-8 so they
//! are read as text; anything that still looks binary is returned untouched.

use std::borrow::Cow;

use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::Encoding;

/// Bytes inspected when sniffing for binary content.
const SNIFF_BYTES: usize = 8 * 1024;
/// Larger buffers are never transcoded (legacy-encoded text files are small; this avoids
/// running the detector over big binaries).
pub const MAX_TRANSCODE_BYTES: usize = 16 * 1024 * 1024;

/// Result of [`normalize_text`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Normalized {
    pub data: Vec<u8>,
    /// Name of the source encoding when the data was transcoded to UTF-8.
    pub transcoded_from: Option<&'static str>,
}

/// Returns UTF-8 text when `data` is text in a detectable encoding, the original bytes
/// otherwise. `truncated` tells whether `data` is only a prefix of the file (a multi-byte
/// character cut at the end is then tolerated).
pub fn normalize_text(data: Vec<u8>, truncated: bool) -> Normalized {
    let keep = |data| Normalized { data, transcoded_from: None };
    if data.len() > MAX_TRANSCODE_BYTES {
        return keep(data);
    }
    // UTF-16 / UTF-8 with a BOM.
    if let Some((encoding, _)) = Encoding::for_bom(&data) {
        if encoding == encoding_rs::UTF_8 {
            return keep(data);
        }
        let (text, _had_errors) = encoding.decode_with_bom_removal(&data);
        if looks_like_text(&text) {
            let out = text.into_owned().into_bytes();
            return Normalized { data: out, transcoded_from: Some(encoding.name()) };
        }
        return keep(data);
    }
    match std::str::from_utf8(&data) {
        Ok(_) => return keep(data),
        Err(e) if truncated && e.error_len().is_none() => return keep(data),
        Err(_) => {}
    }
    if has_nul(&data) {
        return keep(data);
    }
    let mut detector = EncodingDetector::new(Iso2022JpDetection::Deny);
    detector.feed(&data, !truncated);
    let encoding = detector.guess(None, Utf8Detection::Deny);
    match encoding.decode_without_bom_handling_and_without_replacement(&data) {
        Some(text) if looks_like_text(&text) => {
            Normalized { data: text.into_owned().into_bytes(), transcoded_from: Some(encoding.name()) }
        }
        _ => keep(data),
    }
}

/// Decodes bytes for a content search: `None` when the data is binary.
pub fn decode_for_search(data: &[u8]) -> Option<Cow<'_, str>> {
    if let Ok(s) = std::str::from_utf8(data) {
        return if has_nul(data) { None } else { Some(Cow::Borrowed(s)) };
    }
    let normalized = normalize_text(data.to_vec(), false);
    normalized.transcoded_from?;
    String::from_utf8(normalized.data).ok().map(Cow::Owned)
}

/// Quick binary sniff: a NUL byte in the first [`SNIFF_BYTES`] bytes (UTF-16 files carry a BOM
/// and are handled before this check).
pub fn has_nul(data: &[u8]) -> bool {
    data[..data.len().min(SNIFF_BYTES)].contains(&0)
}

/// Text if control characters (other than tab, newlines and form feed) are rare.
fn looks_like_text(text: &str) -> bool {
    let mut total = 0usize;
    let mut control = 0usize;
    for c in text.chars().take(SNIFF_BYTES) {
        total += 1;
        if c == '\0' {
            return false;
        }
        if c.is_control() && !matches!(c, '\t' | '\n' | '\r' | '\u{0c}') {
            control += 1;
        }
    }
    total == 0 || control * 100 <= total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_untouched() {
        let n = normalize_text("ciao è".as_bytes().to_vec(), false);
        assert_eq!(n.data, "ciao è".as_bytes());
        assert!(n.transcoded_from.is_none());
        // cut multi-byte char in a truncated read stays as is
        let cut = "caffè".as_bytes()[..5].to_vec();
        assert_eq!(normalize_text(cut.clone(), true).data, cut);
    }

    #[test]
    fn utf16_with_bom() {
        let mut bytes = vec![0xFF, 0xFE];
        for unit in "Perché sì".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let n = normalize_text(bytes, false);
        assert_eq!(String::from_utf8(n.data).unwrap(), "Perché sì");
        assert_eq!(n.transcoded_from, Some("UTF-16LE"));
    }

    #[test]
    fn windows_1252_detected() {
        let (bytes, _, _) = encoding_rs::WINDOWS_1252.encode("Città di Perugia, caffè e però: è così.");
        let n = normalize_text(bytes.into_owned(), false);
        assert_eq!(String::from_utf8(n.data).unwrap(), "Città di Perugia, caffè e però: è così.");
        assert!(n.transcoded_from.is_some());
    }

    #[test]
    fn binary_kept() {
        let png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0x0D, 0xFF, 0x00];
        let n = normalize_text(png.clone(), false);
        assert_eq!(n.data, png);
        assert!(n.transcoded_from.is_none());
        let noisy: Vec<u8> = (0u8..=255).filter(|b| *b != 0).cycle().take(4000).collect();
        assert!(normalize_text(noisy, false).transcoded_from.is_none());
        assert!(decode_for_search(&[0x00, 0x01, 0x02]).is_none());
        assert_eq!(decode_for_search(b"plain").as_deref(), Some("plain"));
    }
}
