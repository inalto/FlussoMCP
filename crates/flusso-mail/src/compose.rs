//! Outgoing mail: validation, MIME construction (lettre) and reply / forward composition.

use std::str::FromStr;
use std::time::SystemTime;

use flusso_core::backend::{
    BackendError, BackendResult, MailMessage, OutgoingAttachment, OutgoingMail, ReplyMode, ReplyRequest,
};
use flusso_core::models::{MailAccount, MailAddress};
use lettre::message::header::ContentType;
use lettre::message::{Attachment, Mailbox, MultiPart, SinglePart};
use lettre::{Address, Message};

use crate::text;

pub const MAX_RECIPIENTS: usize = 100;
pub const MAX_SUBJECT_CHARS: usize = 998;
pub const MAX_ATTACHMENT_TOTAL_BYTES: usize = 25 * 1024 * 1024;
const MAX_BODY_BYTES: usize = 5 * 1024 * 1024;
const MAX_QUOTED_CHARS: usize = 30_000;
const MAX_REFERENCES: usize = 20;

fn invalid(msg: impl Into<String>) -> BackendError {
    BackendError::InvalidInput(msg.into())
}

/// Rejects CR, LF, NUL and other control characters (tab allowed only when `allow_tab`).
pub fn reject_control_chars(field: &str, value: &str, allow_tab: bool) -> BackendResult<()> {
    if value.chars().any(|c| c.is_control() && !(allow_tab && c == '\t')) {
        return Err(invalid(format!("{field} contains line breaks or control characters")));
    }
    Ok(())
}

/// Validates a name/address pair and turns it into a lettre mailbox.
pub fn to_mailbox(field: &str, a: &MailAddress) -> BackendResult<Mailbox> {
    let email = a.email.trim();
    reject_control_chars(field, email, false)?;
    if email.is_empty() || email.contains(char::is_whitespace) {
        return Err(invalid(format!("{field}: invalid email address '{}'", a.email.trim())));
    }
    let address = Address::from_str(email).map_err(|_| invalid(format!("{field}: invalid email address '{email}'")))?;
    let name = match a.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => {
            reject_control_chars(&format!("{field} name"), n, false)?;
            Some(n.to_string())
        }
        None => None,
    };
    Ok(Mailbox::new(name, address))
}

fn mailboxes(field: &str, list: &[MailAddress]) -> BackendResult<Vec<Mailbox>> {
    list.iter().map(|a| to_mailbox(field, a)).collect()
}

/// The account's own address as a [`MailAddress`].
pub fn own_address(account: &MailAccount) -> MailAddress {
    MailAddress {
        name: account.display_name.clone().filter(|n| !n.trim().is_empty()),
        email: account.email.trim().to_string(),
    }
}

/// Validation of an outgoing mail against its account, without requiring recipients
/// (enough for a draft). Does not touch the network.
pub fn validate_draft(mail: &OutgoingMail, account: &MailAccount) -> BackendResult<()> {
    if !mail.from.email.trim().eq_ignore_ascii_case(account.email.trim()) {
        return Err(invalid(format!(
            "the sender '{}' is not the account address '{}'; sending as another address is not allowed",
            mail.from.email.trim(),
            account.email.trim()
        )));
    }
    to_mailbox("from", &mail.from)?;
    if mail.to.len() + mail.cc.len() + mail.bcc.len() > MAX_RECIPIENTS {
        return Err(invalid(format!("too many recipients (max {MAX_RECIPIENTS})")));
    }
    mailboxes("to", &mail.to)?;
    mailboxes("cc", &mail.cc)?;
    mailboxes("bcc", &mail.bcc)?;
    mailboxes("reply_to", &mail.reply_to)?;
    reject_control_chars("subject", &mail.subject, true)?;
    if mail.subject.chars().count() > MAX_SUBJECT_CHARS {
        return Err(invalid("subject is too long"));
    }
    if mail.body_text.len() + mail.body_html.as_ref().map_or(0, String::len) > MAX_BODY_BYTES {
        return Err(BackendError::TooLarge("message body exceeds 5 MB".into()));
    }
    for id in mail.in_reply_to.iter().chain(mail.references.iter()) {
        reject_control_chars("threading header", id, false)?;
        if id.trim().contains(char::is_whitespace) {
            return Err(invalid("threading headers must be message ids without spaces"));
        }
    }
    let mut total_bytes = 0usize;
    for att in &mail.attachments {
        reject_control_chars("attachment filename", &att.filename, false)?;
        if att.filename.trim().is_empty() {
            return Err(invalid("attachment without a filename"));
        }
        total_bytes += att.data.len();
    }
    if total_bytes > MAX_ATTACHMENT_TOTAL_BYTES {
        return Err(BackendError::TooLarge(format!(
            "attachments exceed {} MB",
            MAX_ATTACHMENT_TOTAL_BYTES / 1024 / 1024
        )));
    }
    Ok(())
}

/// Full validation before sending: [`validate_draft`] plus the recipient rules.
pub fn validate_outgoing(mail: &OutgoingMail, account: &MailAccount) -> BackendResult<()> {
    validate_draft(mail, account)?;
    if mail.to.len() + mail.cc.len() + mail.bcc.len() == 0 {
        return Err(invalid("at least one recipient is required"));
    }
    if mail.to.is_empty() && mail.cc.is_empty() {
        return Err(invalid("at least one 'to' or 'cc' recipient is required"));
    }
    Ok(())
}

/// A new RFC 5322 message id for the sender's domain.
pub fn new_message_id(sender_email: &str) -> String {
    let domain = sender_email.rsplit_once('@').map(|(_, d)| d.trim()).unwrap_or("");
    let domain: String = domain.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-').collect();
    let domain = if domain.is_empty() { "flusso.local" } else { domain.as_str() };
    format!("<{}@{}>", uuid::Uuid::now_v7().simple(), domain)
}

fn safe_filename(name: &str) -> String {
    name.trim().replace(['/', '\\'], "_")
}

fn attachment_part(att: &OutgoingAttachment) -> SinglePart {
    let ct = ContentType::parse(att.content_type.trim())
        .or_else(|_| ContentType::parse("application/octet-stream"))
        .unwrap_or(ContentType::TEXT_PLAIN);
    Attachment::new(safe_filename(&att.filename)).body(att.data.clone(), ct)
}

/// Options of [`build_message`].
#[derive(Debug, Clone)]
pub struct BuildOptions {
    pub message_id: String,
    pub date: SystemTime,
    /// Keep the Bcc header (only for the copy stored in the Sent folder).
    pub keep_bcc: bool,
}

/// Builds the MIME message. The input must already pass [`validate_outgoing`].
pub fn build_message(mail: &OutgoingMail, opts: &BuildOptions) -> BackendResult<Message> {
    let mut b = Message::builder()
        .from(to_mailbox("from", &mail.from)?)
        .subject(mail.subject.trim().to_string())
        .date(opts.date)
        .message_id(Some(opts.message_id.clone()));
    for a in &mail.to {
        b = b.to(to_mailbox("to", a)?);
    }
    for a in &mail.cc {
        b = b.cc(to_mailbox("cc", a)?);
    }
    for a in &mail.bcc {
        b = b.bcc(to_mailbox("bcc", a)?);
    }
    for a in &mail.reply_to {
        b = b.reply_to(to_mailbox("reply_to", a)?);
    }
    if opts.keep_bcc {
        b = b.keep_bcc();
    }
    if mail.to.is_empty() && mail.cc.is_empty() && mail.bcc.is_empty() {
        // A draft without recipients has no derivable envelope; it is only ever stored, never sent.
        let own = to_mailbox("from", &mail.from)?.email;
        let envelope = lettre::address::Envelope::new(Some(own.clone()), vec![own])
            .map_err(|e| invalid(format!("cannot build the message: {e}")))?;
        b = b.envelope(envelope);
    }
    if let Some(id) = mail.in_reply_to.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        b = b.in_reply_to(crate::parse::normalize_message_id(id));
    }
    if !mail.references.is_empty() {
        let refs: Vec<String> = mail.references.iter().map(|r| crate::parse::normalize_message_id(r)).collect();
        b = b.references(refs.join(" "));
    }

    let html = mail.body_html.as_deref().map(str::trim).filter(|h| !h.is_empty());
    let text_part = || SinglePart::plain(mail.body_text.clone());
    let built = match (html, mail.attachments.is_empty()) {
        (None, true) => b.singlepart(text_part()),
        (Some(h), true) => {
            b.multipart(MultiPart::alternative().singlepart(text_part()).singlepart(SinglePart::html(h.to_string())))
        }
        (html, false) => {
            let body = match html {
                Some(h) => MultiPart::alternative().singlepart(text_part()).singlepart(SinglePart::html(h.to_string())),
                None => MultiPart::alternative().singlepart(text_part()),
            };
            let mut mixed = MultiPart::mixed().multipart(body);
            for att in &mail.attachments {
                mixed = mixed.singlepart(attachment_part(att));
            }
            b.multipart(mixed)
        }
    };
    built.map_err(|e| invalid(format!("cannot build the message: {e}")))
}

/// Recipient email addresses of the SMTP envelope (to, cc, bcc), deduplicated.
pub fn envelope_recipients(mail: &OutgoingMail) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for a in mail.to.iter().chain(&mail.cc).chain(&mail.bcc) {
        let e = a.email.trim().to_string();
        if !seen.iter().any(|s| s.eq_ignore_ascii_case(&e)) {
            seen.push(e);
        }
    }
    seen
}

// ---------------------------------------------------------------------------------------------
// Signature
// ---------------------------------------------------------------------------------------------

/// Appends the account signature unless the body already contains it (a reply prepared by
/// [`compose_reply`] carries it above the quote).
pub fn apply_signature(mail: &mut OutgoingMail, signature: Option<&str>) {
    let Some(sig) = signature.map(str::trim).filter(|s| !s.is_empty()) else { return };
    if !mail.body_text.contains(sig) {
        let body = mail.body_text.trim_end().to_string();
        mail.body_text = if body.is_empty() { format!("-- \n{sig}") } else { format!("{body}\n\n-- \n{sig}") };
    }
    if let Some(html) = mail.body_html.as_mut() {
        let sig_html = text::text_to_html(sig);
        if !html.contains(&sig_html) {
            html.push_str(&format!("<br>\n-- <br>\n{sig_html}"));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Reply / forward
// ---------------------------------------------------------------------------------------------

const REPLY_PREFIXES: &[&str] = &["re:", "aw:", "sv:", "antw:", "r:", "res:"];
const FORWARD_PREFIXES: &[&str] = &["fwd:", "fw:", "wg:", "i:", "tr:", "rv:", "enc:"];

fn has_prefix(subject: &str, prefixes: &[&str]) -> bool {
    let s = subject.trim_start().to_lowercase();
    prefixes.iter().any(|p| s.starts_with(p))
}

/// `Re: subject` unless a reply prefix is already there.
pub fn reply_subject(subject: &str) -> String {
    let s = subject.trim();
    if has_prefix(s, REPLY_PREFIXES) {
        s.to_string()
    } else if s.is_empty() {
        "Re:".to_string()
    } else {
        format!("Re: {s}")
    }
}

/// `Fwd: subject` unless a forward prefix is already there.
pub fn forward_subject(subject: &str) -> String {
    let s = subject.trim();
    if has_prefix(s, FORWARD_PREFIXES) {
        s.to_string()
    } else if s.is_empty() {
        "Fwd:".to_string()
    } else {
        format!("Fwd: {s}")
    }
}

fn push_unique(list: &mut Vec<MailAddress>, a: &MailAddress, exclude: &[&str]) {
    let e = a.email.trim();
    let excluded = exclude.iter().any(|x| x.eq_ignore_ascii_case(e));
    if e.is_empty() || excluded || list.iter().any(|x| x.email.eq_ignore_ascii_case(e)) {
        return;
    }
    list.push(MailAddress { name: a.name.clone(), email: e.to_string() });
}

fn format_address(a: &MailAddress) -> String {
    match a.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => format!("{n} <{}>", a.email),
        None => a.email.clone(),
    }
}

fn format_list(list: &[MailAddress]) -> String {
    list.iter().map(format_address).collect::<Vec<_>>().join(", ")
}

fn format_date(m: &MailMessage) -> String {
    m.summary.date.map(|d| d.format("%Y-%m-%d %H:%M UTC").to_string()).unwrap_or_else(|| "unknown date".to_string())
}

/// Builds a reply, reply-all or forward from the original message (pure: no network).
///
/// `own` is the account address; it is never added as a recipient. `forwarded_attachments`
/// are the already downloaded attachments to include in a forward.
pub fn compose_reply(
    original: &MailMessage,
    req: &ReplyRequest,
    own: &MailAddress,
    signature: Option<&str>,
    forwarded_attachments: Vec<OutgoingAttachment>,
) -> BackendResult<OutgoingMail> {
    let exclude = [own.email.as_str()];
    let mut to: Vec<MailAddress> = Vec::new();
    let mut cc: Vec<MailAddress> = Vec::new();

    match req.mode {
        ReplyMode::Reply | ReplyMode::ReplyAll => {
            let primary: Vec<&MailAddress> = if !original.reply_to.is_empty() {
                original.reply_to.iter().collect()
            } else {
                original.summary.from.iter().collect()
            };
            for a in primary {
                push_unique(&mut to, a, &exclude);
            }
            if to.is_empty() {
                // replying to a message we sent ourselves: answer its recipients
                for a in &original.summary.to {
                    push_unique(&mut to, a, &exclude);
                }
            }
            if req.mode == ReplyMode::ReplyAll {
                for a in &original.summary.to {
                    push_unique(&mut to, a, &exclude);
                }
                for a in &original.cc {
                    if !to.iter().any(|t| t.email.eq_ignore_ascii_case(&a.email)) {
                        push_unique(&mut cc, a, &exclude);
                    }
                }
            }
            for a in &req.to {
                push_unique(&mut to, a, &exclude);
            }
        }
        ReplyMode::Forward => {
            for a in &req.to {
                push_unique(&mut to, a, &exclude);
            }
            if to.is_empty() {
                return Err(invalid("a forward needs at least one recipient in 'to'"));
            }
        }
    }
    for a in &req.cc {
        if !to.iter().any(|t| t.email.eq_ignore_ascii_case(&a.email)) {
            push_unique(&mut cc, a, &exclude);
        }
    }
    let mut bcc: Vec<MailAddress> = Vec::new();
    for a in &req.bcc {
        push_unique(&mut bcc, a, &exclude);
    }
    if to.is_empty() && cc.is_empty() {
        return Err(invalid("no recipient could be determined for the reply; pass 'to' explicitly"));
    }

    let subject = match req.mode {
        ReplyMode::Forward => forward_subject(&original.summary.subject),
        _ => reply_subject(&original.summary.subject),
    };

    let (in_reply_to, references) = if req.mode == ReplyMode::Forward {
        (None, Vec::new())
    } else {
        let mut refs = original.references.clone();
        if let Some(id) = original.summary.message_id.as_ref()
            && !refs.iter().any(|r| r == id)
        {
            refs.push(id.clone());
        }
        if refs.len() > MAX_REFERENCES {
            refs.drain(..refs.len() - MAX_REFERENCES);
        }
        (original.summary.message_id.clone(), refs)
    };

    // Body text: new text, signature, then the quoted / forwarded original.
    let sig = signature.map(str::trim).filter(|s| !s.is_empty());
    let mut body_text = req.body_text.trim_end().to_string();
    if let Some(s) = sig
        && !body_text.contains(s)
    {
        body_text.push_str(&format!("\n\n-- \n{s}"));
    }
    let (original_text, cut) = text::truncate_chars(original.body_text.as_deref().unwrap_or(""), MAX_QUOTED_CHARS);
    let quoted_text = if cut { format!("{original_text}\n[quoted text truncated]") } else { original_text };

    let who = original.summary.from.as_ref().map(format_address).unwrap_or_else(|| "unknown sender".to_string());
    let attribution = format!("On {}, {} wrote:", format_date(original), who);
    let forward_header = {
        let mut h = String::from("---------- Forwarded message ----------\n");
        h.push_str(&format!("From: {who}\nDate: {}\nSubject: {}\n", format_date(original), original.summary.subject));
        if !original.summary.to.is_empty() {
            h.push_str(&format!("To: {}\n", format_list(&original.summary.to)));
        }
        if !original.cc.is_empty() {
            h.push_str(&format!("Cc: {}\n", format_list(&original.cc)));
        }
        h
    };

    if req.quote_original {
        match req.mode {
            ReplyMode::Forward => body_text.push_str(&format!("\n\n{forward_header}\n{quoted_text}")),
            _ => body_text.push_str(&format!("\n\n{attribution}\n{}", text::quote_text(&quoted_text))),
        }
    }

    let body_html = req.body_html.as_deref().map(str::trim).filter(|h| !h.is_empty()).map(|html| {
        let mut out = html.to_string();
        if let Some(s) = sig {
            let sig_html = text::text_to_html(s);
            if !out.contains(&sig_html) {
                out.push_str(&format!("<br>\n-- <br>\n{sig_html}"));
            }
        }
        if req.quote_original {
            match req.mode {
                ReplyMode::Forward => out.push_str(&format!(
                    "<br><br>\n<div>{}</div><br>\n<div>{}</div>",
                    text::text_to_html(forward_header.trim_end()),
                    text::text_to_html(&quoted_text)
                )),
                _ => out.push_str(&format!(
                    "<br><br>\n<div>{}</div>\n<blockquote style=\"margin:0 0 0 .8ex;border-left:1px solid #ccc;padding-left:1ex\">{}</blockquote>",
                    text::escape_html(&attribution),
                    text::text_to_html(&quoted_text)
                )),
            }
        }
        out
    });

    let attachments =
        if req.mode == ReplyMode::Forward && req.include_attachments { forwarded_attachments } else { Vec::new() };

    Ok(OutgoingMail {
        from: own.clone(),
        to,
        cc,
        bcc,
        reply_to: Vec::new(),
        subject,
        body_text,
        body_html,
        in_reply_to,
        references,
        attachments,
    })
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;
    use flusso_core::backend::MailSummary;
    use mail_parser::{MessageParser, MimeHeaders};

    use super::*;

    fn addr(name: Option<&str>, email: &str) -> MailAddress {
        MailAddress { name: name.map(String::from), email: email.into() }
    }

    fn account() -> MailAccount {
        let ts = flusso_core::now();
        MailAccount {
            id: "a1".into(),
            name: "Work".into(),
            email: "me@example.com".into(),
            display_name: Some("Me Myself".into()),
            username: "me".into(),
            imap_host: "imap.example.com".into(),
            imap_port: 993,
            imap_security: flusso_core::models::MailSecurity::Tls,
            smtp_host: "smtp.example.com".into(),
            smtp_port: 465,
            smtp_security: flusso_core::models::MailSecurity::Tls,
            secret_ref: None,
            signature: Some("Me\nExample Inc.".into()),
            can_send: true,
            enabled: true,
            last_check_at: None,
            last_check_ok: None,
            last_check_error: None,
            created_at: ts,
            updated_at: ts,
            tag_ids: vec![],
        }
    }

    fn original() -> MailMessage {
        MailMessage {
            summary: MailSummary {
                folder: "INBOX".into(),
                uid: 7,
                message_id: Some("<m3@example.org>".into()),
                subject: "Budget".into(),
                from: Some(addr(Some("Alice"), "alice@example.org")),
                to: vec![addr(None, "me@example.com"), addr(Some("Bob"), "bob@example.org")],
                date: Some(chrono::Utc.with_ymd_and_hms(2026, 12, 1, 9, 30, 0).unwrap()),
                seen: true,
                flagged: false,
                has_attachments: false,
                size: None,
                snippet: None,
            },
            cc: vec![addr(None, "carol@example.org"), addr(None, "ME@example.com")],
            bcc: vec![],
            reply_to: vec![],
            in_reply_to: Some("<m2@example.org>".into()),
            references: vec!["<m1@example.org>".into(), "<m2@example.org>".into()],
            body_text: Some("Line one\nLine two".into()),
            body_html: None,
            body_truncated: false,
            attachments: vec![],
        }
    }

    fn req(mode: ReplyMode) -> ReplyRequest {
        ReplyRequest {
            folder: "INBOX".into(),
            uid: 7,
            mode,
            body_text: "Thanks!".into(),
            body_html: None,
            to: vec![],
            cc: vec![],
            bcc: vec![],
            quote_original: true,
            include_attachments: false,
        }
    }

    fn simple_mail() -> OutgoingMail {
        OutgoingMail {
            from: addr(Some("Me Myself"), "me@example.com"),
            to: vec![addr(Some("Alice"), "alice@example.org")],
            cc: vec![],
            bcc: vec![],
            reply_to: vec![],
            subject: "Hello".into(),
            body_text: "Body".into(),
            body_html: None,
            in_reply_to: None,
            references: vec![],
            attachments: vec![],
        }
    }

    fn opts() -> BuildOptions {
        BuildOptions { message_id: "<id1@example.com>".into(), date: SystemTime::now(), keep_bcc: false }
    }

    #[test]
    fn reply_goes_to_sender_and_threads() {
        let own = addr(Some("Me"), "me@example.com");
        let m = compose_reply(&original(), &req(ReplyMode::Reply), &own, None, vec![]).unwrap();
        assert_eq!(m.to, vec![addr(Some("Alice"), "alice@example.org")]);
        assert!(m.cc.is_empty());
        assert_eq!(m.subject, "Re: Budget");
        assert_eq!(m.in_reply_to.as_deref(), Some("<m3@example.org>"));
        assert_eq!(m.references, vec!["<m1@example.org>", "<m2@example.org>", "<m3@example.org>"]);
        assert!(m.body_text.starts_with("Thanks!"));
        assert!(m.body_text.contains("On 2026-12-01 09:30 UTC, Alice <alice@example.org> wrote:"));
        assert!(m.body_text.contains("> Line one\n> Line two"));
    }

    #[test]
    fn reply_prefers_reply_to_header() {
        let mut o = original();
        o.reply_to = vec![addr(None, "list@example.org")];
        let own = addr(None, "me@example.com");
        let m = compose_reply(&o, &req(ReplyMode::Reply), &own, None, vec![]).unwrap();
        assert_eq!(m.to, vec![addr(None, "list@example.org")]);
    }

    #[test]
    fn reply_all_collects_everyone_except_me() {
        let own = addr(None, "me@example.com");
        let mut r = req(ReplyMode::ReplyAll);
        r.cc = vec![addr(None, "dave@example.org"), addr(None, "alice@example.org")];
        let m = compose_reply(&original(), &r, &own, None, vec![]).unwrap();
        let to: Vec<&str> = m.to.iter().map(|a| a.email.as_str()).collect();
        let cc: Vec<&str> = m.cc.iter().map(|a| a.email.as_str()).collect();
        assert_eq!(to, vec!["alice@example.org", "bob@example.org"]);
        assert_eq!(cc, vec!["carol@example.org", "dave@example.org"]);
    }

    #[test]
    fn reply_to_own_message_answers_the_recipients() {
        let mut o = original();
        o.summary.from = Some(addr(None, "me@example.com"));
        let own = addr(None, "me@example.com");
        let m = compose_reply(&o, &req(ReplyMode::Reply), &own, None, vec![]).unwrap();
        assert_eq!(m.to, vec![addr(Some("Bob"), "bob@example.org")]);
    }

    #[test]
    fn forward_needs_recipients_and_has_no_threading() {
        let own = addr(None, "me@example.com");
        assert!(compose_reply(&original(), &req(ReplyMode::Forward), &own, None, vec![]).is_err());
        let mut r = req(ReplyMode::Forward);
        r.to = vec![addr(None, "zed@example.net")];
        r.include_attachments = true;
        let att =
            OutgoingAttachment { filename: "a.txt".into(), content_type: "text/plain".into(), data: b"x".to_vec() };
        let m = compose_reply(&original(), &r, &own, None, vec![att]).unwrap();
        assert_eq!(m.subject, "Fwd: Budget");
        assert!(m.in_reply_to.is_none() && m.references.is_empty());
        assert!(m.body_text.contains("---------- Forwarded message ----------"));
        assert!(m.body_text.contains("Subject: Budget"));
        assert!(m.body_text.contains("Line one\nLine two"));
        assert!(!m.body_text.contains("> Line one"));
        assert_eq!(m.attachments.len(), 1);
    }

    #[test]
    fn attachments_only_forwarded_when_requested() {
        let own = addr(None, "me@example.com");
        let mut r = req(ReplyMode::Forward);
        r.to = vec![addr(None, "zed@example.net")];
        let att = OutgoingAttachment { filename: "a.txt".into(), content_type: "text/plain".into(), data: vec![1] };
        let m = compose_reply(&original(), &r, &own, None, vec![att]).unwrap();
        assert!(m.attachments.is_empty());
    }

    #[test]
    fn subject_prefixes_are_not_duplicated() {
        assert_eq!(reply_subject("Re: x"), "Re: x");
        assert_eq!(reply_subject("AW: x"), "AW: x");
        assert_eq!(reply_subject("x"), "Re: x");
        assert_eq!(forward_subject("Fwd: x"), "Fwd: x");
        assert_eq!(forward_subject("I: x"), "I: x");
        assert_eq!(forward_subject("x"), "Fwd: x");
    }

    #[test]
    fn signature_sits_above_the_quote_and_is_not_duplicated() {
        let own = addr(None, "me@example.com");
        let m = compose_reply(&original(), &req(ReplyMode::Reply), &own, Some("Me\nExample Inc."), vec![]).unwrap();
        let sig_pos = m.body_text.find("-- \nMe\nExample Inc.").unwrap();
        let quote_pos = m.body_text.find("wrote:").unwrap();
        assert!(sig_pos < quote_pos);
        let mut again = m.clone();
        apply_signature(&mut again, Some("Me\nExample Inc."));
        assert_eq!(again.body_text, m.body_text);
    }

    #[test]
    fn html_reply_escapes_the_original() {
        let mut o = original();
        o.body_text = Some("<script>x</script> & more".into());
        let own = addr(None, "me@example.com");
        let mut r = req(ReplyMode::Reply);
        r.body_html = Some("<p>Thanks!</p>".into());
        let m = compose_reply(&o, &r, &own, None, vec![]).unwrap();
        let html = m.body_html.unwrap();
        assert!(html.starts_with("<p>Thanks!</p>"));
        assert!(html.contains("&lt;script&gt;x&lt;/script&gt; &amp; more"));
        assert!(html.contains("<blockquote"));
    }

    #[test]
    fn send_signature_is_appended_once() {
        let mut m = simple_mail();
        apply_signature(&mut m, Some("Cheers\nMe"));
        assert_eq!(m.body_text, "Body\n\n-- \nCheers\nMe");
        apply_signature(&mut m, Some("Cheers\nMe"));
        assert_eq!(m.body_text, "Body\n\n-- \nCheers\nMe");
    }

    #[test]
    fn validation_accepts_a_good_mail() {
        assert!(validate_outgoing(&simple_mail(), &account()).is_ok());
    }

    #[test]
    fn validation_rejects_foreign_sender() {
        let mut m = simple_mail();
        m.from.email = "boss@example.com".into();
        assert!(matches!(validate_outgoing(&m, &account()), Err(BackendError::InvalidInput(_))));
    }

    #[test]
    fn header_injection_is_rejected_everywhere() {
        let acc = account();
        type Mutation = Box<dyn Fn(&mut OutgoingMail)>;
        let cases: Vec<Mutation> = vec![
            Box::new(|m| m.subject = "Hi\r\nBcc: evil@example.com".into()),
            Box::new(|m| m.subject = "Hi\nX-Evil: 1".into()),
            Box::new(|m| m.to[0].email = "a@example.org\r\nBcc: evil@example.com".into()),
            Box::new(|m| m.to[0].name = Some("Al\r\nBcc: evil@example.com".into())),
            Box::new(|m| m.cc = vec![addr(None, "x@example.org\nBcc: y@example.org")]),
            Box::new(|m| m.bcc = vec![addr(Some("a\rb"), "x@example.org")]),
            Box::new(|m| m.reply_to = vec![addr(None, "x@example.org\r\nX: y")]),
            Box::new(|m| m.in_reply_to = Some("<a@b>\r\nBcc: z@z.z".into())),
            Box::new(|m| m.references = vec!["<a@b> <c@d>".into()]),
            Box::new(|m| {
                m.attachments = vec![OutgoingAttachment {
                    filename: "a\r\nb.txt".into(),
                    content_type: "text/plain".into(),
                    data: vec![],
                }]
            }),
        ];
        for (i, mutate) in cases.iter().enumerate() {
            let mut m = simple_mail();
            mutate(&mut m);
            assert!(matches!(validate_outgoing(&m, &acc), Err(BackendError::InvalidInput(_))), "case {i}");
        }
    }

    #[test]
    fn validation_rejects_bad_addresses_and_counts() {
        let acc = account();
        for bad in ["", "plain", "a b@example.org", "a@", "@example.org", "a@@b.c"] {
            let mut m = simple_mail();
            m.to[0].email = bad.into();
            assert!(validate_outgoing(&m, &acc).is_err(), "{bad:?}");
        }
        let mut m = simple_mail();
        m.to.clear();
        assert!(validate_outgoing(&m, &acc).is_err());
        let mut m = simple_mail();
        m.to = (0..101).map(|i| addr(None, &format!("u{i}@example.org"))).collect();
        assert!(validate_outgoing(&m, &acc).is_err());
        let mut m = simple_mail();
        m.to.clear();
        m.bcc = vec![addr(None, "hidden@example.org")];
        assert!(validate_outgoing(&m, &acc).is_err(), "bcc only is refused");
    }

    #[test]
    fn mime_text_only_round_trips() {
        let mut m = simple_mail();
        m.cc = vec![addr(None, "cc@example.org")];
        m.bcc = vec![addr(None, "hidden@example.org")];
        m.subject = "Prova perché sì ✓".into();
        m.body_text = "Ciao è tutto ok\nSecond".into();
        m.in_reply_to = Some("<orig@example.org>".into());
        m.references = vec!["<root@example.org>".into(), "<orig@example.org>".into()];
        let msg = build_message(&m, &opts()).unwrap();
        let raw = msg.formatted();
        let parsed = MessageParser::default().parse(&raw).unwrap();
        assert_eq!(parsed.subject(), Some("Prova perché sì ✓"));
        assert_eq!(parsed.message_id(), Some("id1@example.com"));
        assert_eq!(parsed.from().unwrap().first().unwrap().address(), Some("me@example.com"));
        assert_eq!(parsed.to().unwrap().first().unwrap().name(), Some("Alice"));
        assert!(parsed.bcc().is_none(), "Bcc must not be on the wire");
        assert_eq!(parsed.body_text(0).unwrap().trim().replace("\r\n", "\n"), "Ciao è tutto ok\nSecond");
        let text = String::from_utf8_lossy(&raw);
        assert!(text.contains("In-Reply-To: <orig@example.org>"), "{text}");
        assert!(text.contains("References: <root@example.org> <orig@example.org>"), "{text}");
        assert!(text.contains("Date: "));
        let env = msg.envelope();
        let rcpt: Vec<String> = env.to().iter().map(|a| a.to_string()).collect();
        assert_eq!(rcpt, vec!["alice@example.org", "cc@example.org", "hidden@example.org"]);
    }

    #[test]
    fn bcc_is_kept_for_the_sent_copy() {
        let mut m = simple_mail();
        m.bcc = vec![addr(None, "hidden@example.org")];
        let mut o = opts();
        o.keep_bcc = true;
        let raw = build_message(&m, &o).unwrap().formatted();
        assert!(String::from_utf8_lossy(&raw).contains("Bcc: hidden@example.org"));
    }

    #[test]
    fn mime_with_html_and_attachment() {
        let mut m = simple_mail();
        m.body_html = Some("<p>Hello <b>world</b></p>".into());
        m.attachments = vec![OutgoingAttachment {
            filename: "dir/relazione.pdf".into(),
            content_type: "application/pdf".into(),
            data: b"%PDF-1.4 test".to_vec(),
        }];
        let raw = build_message(&m, &opts()).unwrap().formatted();
        let parsed = MessageParser::default().parse(&raw).unwrap();
        assert_eq!(parsed.body_text(0).unwrap().trim(), "Body");
        assert!(parsed.body_html(0).unwrap().contains("<b>world</b>"));
        let atts: Vec<_> = parsed.attachments().collect();
        assert_eq!(atts.len(), 1);
        assert_eq!(atts[0].contents(), b"%PDF-1.4 test");
        assert_eq!(atts[0].attachment_name(), Some("dir_relazione.pdf"));
    }

    #[test]
    fn mime_attachment_with_invalid_content_type_falls_back() {
        let mut m = simple_mail();
        m.attachments =
            vec![OutgoingAttachment { filename: "n.txt".into(), content_type: "bogus".into(), data: b"hi".to_vec() }];
        let raw = build_message(&m, &opts()).unwrap().formatted();
        let parsed = MessageParser::default().parse(&raw).unwrap();
        assert_eq!(parsed.body_text(0).unwrap().trim(), "Body");
        assert_eq!(parsed.attachment_count(), 1);
    }

    #[test]
    fn message_ids_use_the_sender_domain() {
        let id = new_message_id("me@example.com");
        assert!(id.starts_with('<') && id.ends_with("@example.com>"), "{id}");
        assert_ne!(id, new_message_id("me@example.com"));
        assert!(new_message_id("weird").ends_with("@flusso.local>"));
    }

    #[test]
    fn envelope_recipients_are_deduplicated() {
        let mut m = simple_mail();
        m.cc = vec![addr(None, "ALICE@example.org")];
        m.bcc = vec![addr(None, "z@example.org")];
        assert_eq!(envelope_recipients(&m), vec!["alice@example.org", "z@example.org"]);
    }
}
