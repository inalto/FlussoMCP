//! Conversion of raw RFC 5322 messages (via `mail-parser`) into the core models.

use flusso_core::Timestamp;
use flusso_core::backend::{AttachmentInfo, BackendError, BackendResult, MailMessage, MailSummary, ReadMailOptions};
use flusso_core::models::MailAddress;
use mail_parser::{Address, HeaderValue, Message, MessageParser, MessagePart, MimeHeaders, PartType};

use crate::text;

/// Largest message the backend downloads in full (the whole RFC 822 text is parsed in memory).
pub const MAX_MESSAGE_BYTES: u64 = 40 * 1024 * 1024;

/// Server side facts about a message that are not part of its headers.
#[derive(Debug, Clone, Default)]
pub struct MsgMeta {
    pub folder: String,
    pub uid: u32,
    pub seen: bool,
    pub flagged: bool,
    pub size: Option<u64>,
    pub internal_date: Option<Timestamp>,
    pub has_attachments: bool,
}

/// An attachment of a parsed message with its position in the parts table.
#[derive(Debug, Clone)]
pub struct AttachmentEntry {
    pub info: AttachmentInfo,
    pub part_index: usize,
}

/// Wraps a message id in angle brackets (`abc@host` -> `<abc@host>`).
pub fn normalize_message_id(id: &str) -> String {
    let t = id.trim().trim_start_matches('<').trim_end_matches('>').trim();
    format!("<{t}>")
}

pub fn parse_raw(raw: &[u8]) -> BackendResult<Message<'_>> {
    MessageParser::default()
        .parse(raw)
        .ok_or_else(|| BackendError::Protocol("the server returned a message that cannot be parsed".into()))
}

fn clean_header_text(s: &str) -> String {
    s.chars().filter(|c| !c.is_control() || *c == ' ').collect::<String>().trim().to_string()
}

/// Flattens an address header (groups included) into model addresses.
pub fn addresses(addr: Option<&Address<'_>>) -> Vec<MailAddress> {
    let Some(addr) = addr else { return Vec::new() };
    addr.iter()
        .filter_map(|a| {
            let email = a.address()?.trim();
            if email.is_empty() {
                return None;
            }
            let name = a.name().map(clean_header_text).filter(|n| !n.is_empty());
            Some(MailAddress { name, email: email.to_string() })
        })
        .collect()
}

fn to_timestamp(dt: &mail_parser::DateTime) -> Option<Timestamp> {
    chrono::DateTime::from_timestamp(dt.to_timestamp(), 0)
}

fn header_ids(value: &HeaderValue<'_>) -> Vec<String> {
    let raw: Vec<String> = match value {
        HeaderValue::Text(t) => t.split_whitespace().map(str::to_string).collect(),
        HeaderValue::TextList(l) => l.iter().flat_map(|t| t.split_whitespace().map(str::to_string)).collect(),
        _ => Vec::new(),
    };
    raw.iter().map(|s| normalize_message_id(s)).filter(|s| s.len() > 2).collect()
}

/// Builds the lightweight summary of a message (headers only are enough).
pub fn summary_from_message(msg: &Message<'_>, meta: &MsgMeta, snippet: Option<String>) -> MailSummary {
    MailSummary {
        folder: meta.folder.clone(),
        uid: meta.uid,
        message_id: msg.message_id().map(normalize_message_id),
        subject: clean_header_text(msg.subject().unwrap_or("")),
        from: addresses(msg.from()).into_iter().next(),
        to: addresses(msg.to()),
        date: msg.date().and_then(to_timestamp).or(meta.internal_date),
        seen: meta.seen,
        flagged: meta.flagged,
        has_attachments: meta.has_attachments,
        size: meta.size,
        snippet,
    }
}

/// IMAP part numbers (`1`, `2.1`...) of the leaf parts, as `(part index, number)`.
fn numbered_leaves(msg: &Message<'_>) -> Vec<(usize, String)> {
    fn visit(msg: &Message<'_>, idx: usize, number: String, out: &mut Vec<(usize, String)>) {
        let Some(part) = msg.parts.get(idx) else { return };
        match &part.body {
            PartType::Multipart(children) => {
                for (i, child) in children.iter().enumerate() {
                    visit(msg, *child as usize, format!("{number}.{}", i + 1), out);
                }
            }
            _ => out.push((idx, number)),
        }
    }
    let mut out = Vec::new();
    match msg.parts.first().map(|p| &p.body) {
        Some(PartType::Multipart(children)) => {
            for (i, child) in children.iter().enumerate() {
                visit(msg, *child as usize, (i + 1).to_string(), &mut out);
            }
        }
        Some(_) => out.push((0, "1".to_string())),
        None => {}
    }
    out
}

fn content_type_string(part: &MessagePart<'_>) -> String {
    match part.content_type() {
        Some(ct) => match ct.subtype() {
            Some(sub) => format!("{}/{}", ct.ctype(), sub).to_lowercase(),
            None => ct.ctype().to_lowercase(),
        },
        None => match part.body {
            PartType::Message(_) => "message/rfc822".to_string(),
            PartType::Text(_) => "text/plain".to_string(),
            PartType::Html(_) => "text/html".to_string(),
            _ => "application/octet-stream".to_string(),
        },
    }
}

/// Lists attachments (including inline images) with their IMAP part numbers.
pub fn attachments_of(msg: &Message<'_>) -> Vec<AttachmentEntry> {
    let numbers = numbered_leaves(msg);
    let mut out = Vec::new();
    for &att_idx in &msg.attachments {
        let idx = att_idx as usize;
        let Some(part) = msg.parts.get(idx) else { continue };
        let Some((_, number)) = numbers.iter().find(|(i, _)| *i == idx) else { continue };
        let disposition_attachment =
            part.content_disposition().is_some_and(|d| d.ctype().eq_ignore_ascii_case("attachment"));
        let inline = !disposition_attachment
            && (part.content_id().is_some()
                || part.content_disposition().is_some_and(|d| d.ctype().eq_ignore_ascii_case("inline")));
        let filename = part.attachment_name().map(clean_header_text).filter(|n| !n.is_empty()).or_else(|| {
            // a forwarded message has no name: use its subject
            part.message().and_then(|m| m.subject()).map(|s| format!("{}.eml", clean_header_text(s)))
        });
        out.push(AttachmentEntry {
            info: AttachmentInfo {
                part_id: number.clone(),
                filename,
                content_type: content_type_string(part),
                size: Some(part.len() as u64),
                inline,
            },
            part_index: idx,
        });
    }
    out
}

/// Plain text body: text/plain parts, or the HTML converted to text when there is no plain part.
pub fn plain_body(msg: &Message<'_>) -> Option<String> {
    let plain: Vec<&str> = msg
        .text_body
        .iter()
        .filter_map(|id| match msg.parts.get(*id as usize).map(|p| &p.body) {
            Some(PartType::Text(t)) => Some(t.as_ref()),
            _ => None,
        })
        .collect();
    if !plain.is_empty() {
        let joined = plain.join("\n\n");
        return Some(text::tidy_text(&joined));
    }
    let html = html_body_raw(msg)?;
    Some(text::html_to_text(&html))
}

fn html_body_raw(msg: &Message<'_>) -> Option<String> {
    let parts: Vec<&str> = msg
        .html_body
        .iter()
        .filter_map(|id| match msg.parts.get(*id as usize).map(|p| &p.body) {
            Some(PartType::Html(h)) => Some(h.as_ref()),
            _ => None,
        })
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n"))
}

/// Builds the complete [`MailMessage`].
pub fn full_message(msg: &Message<'_>, meta: &MsgMeta, opts: &ReadMailOptions) -> MailMessage {
    let attachments: Vec<AttachmentInfo> = attachments_of(msg).into_iter().map(|a| a.info).collect();
    let mut meta = meta.clone();
    meta.has_attachments = attachments.iter().any(|a| !a.inline) || meta.has_attachments;
    let body = plain_body(msg);
    let (body_text, cut_text) = match body {
        Some(b) => {
            let (t, cut) = text::truncate_chars(&b, opts.max_body_chars);
            (Some(t), cut)
        }
        None => (None, false),
    };
    let (body_html, cut_html) = if opts.include_html {
        match html_body_raw(msg) {
            Some(h) => {
                let (t, cut) = text::truncate_chars(&text::sanitize_html(&h), opts.max_body_chars);
                (Some(t), cut)
            }
            None => (None, false),
        }
    } else {
        (None, false)
    };
    let snippet = body_text.as_deref().map(|b| text::snippet(b, 200)).filter(|s| !s.is_empty());
    let summary = summary_from_message(msg, &meta, snippet);
    MailMessage {
        summary,
        cc: addresses(msg.cc()),
        bcc: addresses(msg.bcc()),
        reply_to: addresses(msg.reply_to()),
        in_reply_to: header_ids(msg.in_reply_to()).into_iter().next(),
        references: header_ids(msg.references()),
        body_text,
        body_html,
        body_truncated: cut_text || cut_html,
        attachments,
    }
}

/// Decoded bytes of an attachment part.
pub fn attachment_bytes<'a>(msg: &'a Message<'_>, part_index: usize) -> Option<&'a [u8]> {
    msg.parts.get(part_index).map(|p| p.contents())
}

/// Kind of a BODYSTRUCTURE leaf, for [`part_is_attachment`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartKind {
    /// `message/rfc822` (an attached e-mail).
    Message,
    Text,
    Basic,
}

/// Whether one body part counts as an attachment: an explicit `attachment` disposition, an
/// attached message unless it is inline, or a non-text non-image part without disposition.
/// Signature parts of S/MIME and PGP signed mail are not attachments.
pub fn part_is_attachment(kind: PartKind, ty: &str, subtype: &str, disposition: Option<&str>) -> bool {
    if disposition.is_some_and(|d| d.eq_ignore_ascii_case("attachment")) {
        return true;
    }
    match kind {
        PartKind::Message => !disposition.is_some_and(|d| d.eq_ignore_ascii_case("inline")),
        PartKind::Text => false,
        PartKind::Basic => {
            let t = ty.to_ascii_lowercase();
            let sub = subtype.to_ascii_lowercase();
            let signature =
                t == "application" && matches!(sub.as_str(), "pkcs7-signature" | "x-pkcs7-signature" | "pgp-signature");
            disposition.is_none() && t != "image" && t != "text" && !signature
        }
    }
}

/// Whether an IMAP BODYSTRUCTURE contains a real attachment.
pub fn bodystructure_has_attachment(bs: &async_imap::imap_proto::BodyStructure<'_>) -> bool {
    use async_imap::imap_proto::BodyStructure as B;
    let check = |kind: PartKind, common: &async_imap::imap_proto::BodyContentCommon<'_>| {
        part_is_attachment(kind, &common.ty.ty, &common.ty.subtype, common.disposition.as_ref().map(|d| d.ty.as_ref()))
    };
    match bs {
        B::Multipart { bodies, .. } => bodies.iter().any(bodystructure_has_attachment),
        B::Message { common, .. } => check(PartKind::Message, common),
        B::Text { common, .. } => check(PartKind::Text, common),
        B::Basic { common, .. } => check(PartKind::Basic, common),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn attachment_detection_ignores_signatures_and_counts_attached_messages() {
        assert!(part_is_attachment(PartKind::Basic, "application", "pdf", None));
        assert!(!part_is_attachment(PartKind::Basic, "application", "pkcs7-signature", None));
        assert!(!part_is_attachment(PartKind::Basic, "APPLICATION", "x-pkcs7-signature", None));
        assert!(!part_is_attachment(PartKind::Basic, "application", "pgp-signature", None));
        assert!(part_is_attachment(PartKind::Basic, "application", "pgp-signature", Some("attachment")));
        assert!(!part_is_attachment(PartKind::Basic, "image", "png", None));
        assert!(part_is_attachment(PartKind::Message, "message", "rfc822", None));
        assert!(!part_is_attachment(PartKind::Message, "message", "rfc822", Some("inline")));
        assert!(!part_is_attachment(PartKind::Text, "text", "plain", None));
        assert!(part_is_attachment(PartKind::Text, "text", "csv", Some("ATTACHMENT")));
    }

    pub const SAMPLE: &str = "From: =?UTF-8?Q?Mario_Rossi?= <mario@example.com>\r\n\
To: Alice <alice@example.org>, bob@example.org\r\n\
Cc: carol@example.org\r\n\
Subject: =?UTF-8?Q?Fattura_di_dicembre_=E2=82=AC?=\r\n\
Date: Tue, 15 Dec 2026 10:30:00 +0100\r\n\
Message-ID: <abc123@example.com>\r\n\
In-Reply-To: <prev@example.com>\r\n\
References: <root@example.com> <prev@example.com>\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"BOUND\"\r\n\r\n\
--BOUND\r\n\
Content-Type: multipart/alternative; boundary=\"ALT\"\r\n\r\n\
--ALT\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
Content-Transfer-Encoding: quoted-printable\r\n\r\n\
Ciao, la fattura =C3=A8 allegata.\r\nSaluti\r\n\
--ALT\r\n\
Content-Type: text/html; charset=utf-8\r\n\r\n\
<p>Ciao, la fattura &egrave; allegata.</p><script>x()</script>\r\n\
--ALT--\r\n\
--BOUND\r\n\
Content-Type: application/pdf; name=\"fattura.pdf\"\r\n\
Content-Disposition: attachment; filename=\"fattura.pdf\"\r\n\
Content-Transfer-Encoding: base64\r\n\r\n\
JVBERi0xLjQK\r\n\
--BOUND--\r\n";

    fn meta() -> MsgMeta {
        MsgMeta { folder: "INBOX".into(), uid: 42, seen: true, ..Default::default() }
    }

    #[test]
    fn parses_headers_and_bodies() {
        let msg = parse_raw(SAMPLE.as_bytes()).unwrap();
        let m = full_message(&msg, &meta(), &ReadMailOptions { include_html: true, ..Default::default() });
        assert_eq!(m.summary.subject, "Fattura di dicembre €");
        assert_eq!(m.summary.from.as_ref().unwrap().name.as_deref(), Some("Mario Rossi"));
        assert_eq!(m.summary.from.as_ref().unwrap().email, "mario@example.com");
        assert_eq!(m.summary.to.len(), 2);
        assert_eq!(m.cc[0].email, "carol@example.org");
        assert_eq!(m.summary.message_id.as_deref(), Some("<abc123@example.com>"));
        assert_eq!(m.in_reply_to.as_deref(), Some("<prev@example.com>"));
        assert_eq!(m.references, vec!["<root@example.com>", "<prev@example.com>"]);
        assert_eq!(m.summary.date.unwrap().to_rfc3339(), "2026-12-15T09:30:00+00:00");
        assert!(m.body_text.as_ref().unwrap().contains("la fattura è allegata."));
        let html = m.body_html.unwrap();
        assert!(html.contains("allegata") && !html.contains("script"));
        assert!(m.summary.has_attachments);
        assert!(!m.body_truncated);
    }

    #[test]
    fn lists_attachments_with_part_numbers() {
        let msg = parse_raw(SAMPLE.as_bytes()).unwrap();
        let atts = attachments_of(&msg);
        assert_eq!(atts.len(), 1);
        assert_eq!(atts[0].info.part_id, "2");
        assert_eq!(atts[0].info.filename.as_deref(), Some("fattura.pdf"));
        assert_eq!(atts[0].info.content_type, "application/pdf");
        assert!(!atts[0].info.inline);
        assert_eq!(attachment_bytes(&msg, atts[0].part_index).unwrap(), b"%PDF-1.4\n");
        assert_eq!(atts[0].info.size, Some(9));
    }

    #[test]
    fn html_only_message_becomes_text() {
        let raw = "From: a@b.c\r\nSubject: x\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<h1>Title</h1><p>Body <b>text</b></p>";
        let msg = parse_raw(raw.as_bytes()).unwrap();
        let m = full_message(&msg, &meta(), &ReadMailOptions::default());
        let t = m.body_text.unwrap();
        assert!(t.contains("Title") && t.contains("Body text"), "{t}");
        assert!(m.body_html.is_none());
    }

    #[test]
    fn truncates_long_bodies() {
        let raw = format!("From: a@b.c\r\nSubject: x\r\n\r\n{}", "word ".repeat(100));
        let msg = parse_raw(raw.as_bytes()).unwrap();
        let m = full_message(&msg, &meta(), &ReadMailOptions { max_body_chars: 20, ..Default::default() });
        assert_eq!(m.body_text.unwrap().chars().count(), 20);
        assert!(m.body_truncated);
    }

    #[test]
    fn summary_from_headers_only() {
        let hdr = "From: x@y.z\r\nSubject: Hello\r\nDate: Mon, 1 Jan 2024 00:00:00 +0000\r\n\r\n";
        let msg = MessageParser::default().parse_headers(hdr.as_bytes()).unwrap();
        let s = summary_from_message(&msg, &meta(), None);
        assert_eq!(s.subject, "Hello");
        assert_eq!(s.uid, 42);
        assert!(s.seen);
    }

    #[test]
    fn decodes_multibyte_charsets() {
        // "你好" in GB2312, as an encoded-word subject and as the body.
        let mut raw =
            b"From: a@b.c\r\nSubject: =?gb2312?B?xOO6ww==?=\r\nContent-Type: text/plain; charset=gb2312\r\n\r\n"
                .to_vec();
        raw.extend_from_slice(&[0xC4, 0xE3, 0xBA, 0xC3]);
        let msg = parse_raw(&raw).unwrap();
        let m = full_message(&msg, &meta(), &ReadMailOptions::default());
        assert_eq!(m.summary.subject, "你好");
        assert_eq!(m.body_text.as_deref().map(str::trim), Some("你好"));
    }

    #[test]
    fn normalizes_message_ids() {
        assert_eq!(normalize_message_id("a@b"), "<a@b>");
        assert_eq!(normalize_message_id(" <a@b> "), "<a@b>");
    }
}
