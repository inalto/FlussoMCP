//! IMAP + SMTP implementation of [`flusso_core::MailBackend`].
//!
//! * IMAP over rustls (implicit TLS, STARTTLS, or plain when the account says `none`) built on
//!   `async-imap`; SMTP through `lettre` with rustls; messages parsed with `mail-parser`.
//! * The backend is stateless: every call opens a connection, does its work under an overall
//!   timeout, logs out and drops it.
//! * No secret is ever logged or put into an error message.
//!
//! Limits worth knowing: messages above 40 MB are not downloaded, outgoing attachments are capped
//! at 25 MB in total, bodies at 5 MB, and a search returns at most 200 messages.

mod compose;
mod conn;
mod error;
mod folders;
mod ops;
mod parse;
mod search;
mod smtp;
mod text;
mod utf7;

use std::time::{Duration, Instant, SystemTime};

use async_trait::async_trait;
use flusso_core::backend::{
    AttachmentInfo, BackendError, BackendResult, ConnectionReport, DeleteReceipt, DeleteTarget, DraftReceipt,
    FlagChange, MailBackend, MailFolder, MailMessage, MailQuery, MailSummary, MoveReceipt, OutgoingAttachment,
    OutgoingMail, ReadMailOptions, ReplyMode, ReplyRequest, SendReceipt, SpecialUse,
};
use flusso_core::models::MailAccount;
use lettre::AsyncTransport;

use crate::compose::BuildOptions;

pub use crate::folders::{detect_special_use, resolve_folder};
pub use crate::search::{SearchCriteria, build_criteria};

/// Overall deadline of an IMAP operation (connect, login, commands, logout).
const OP_TIMEOUT: Duration = Duration::from_secs(60);
/// Overall deadline of an SMTP delivery (large attachments take time).
const SEND_TIMEOUT: Duration = Duration::from_secs(120);
const LOGOUT_TIMEOUT: Duration = Duration::from_secs(3);

/// Runs the body with an authenticated session under an overall timeout and always logs out.
/// The body sees the session as `s` (a `Session`, use `&mut s`) and must evaluate to a
/// `BackendResult`.
macro_rules! imap_op {
    ($account:expr, $secret:expr, $timeout:expr, |$s:ident| $body:block) => {{
        let account: &MailAccount = $account;
        let secret: &str = $secret;
        if secret.is_empty() {
            return Err(BackendError::Secret("no password is stored for this account".into()));
        }
        let fut = async {
            let mut $s = conn::connect(account, secret).await?;
            let result: BackendResult<_> = async { $body }.await;
            let _ = tokio::time::timeout(LOGOUT_TIMEOUT, $s.logout()).await;
            result
        };
        match tokio::time::timeout($timeout, fut).await {
            Ok(r) => r,
            Err(_) => Err(BackendError::Timeout(format!(
                "the mail server {} did not answer in time",
                account.imap_host.trim()
            ))),
        }
    }};
}

/// A downloaded attachment (see [`ImapSmtpBackend::read_attachment`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentContent {
    pub info: AttachmentInfo,
    pub data: Vec<u8>,
}

/// Stateless IMAP/SMTP mail backend.
#[derive(Debug, Clone, Copy, Default)]
pub struct ImapSmtpBackend;

impl ImapSmtpBackend {
    pub fn new() -> Self {
        Self
    }

    /// Downloads one attachment by IMAP part id (`MailMessage::attachments[].part_id`).
    /// Fails with `TooLarge` when the decoded content exceeds `max_bytes`.
    pub async fn read_attachment(
        &self,
        account: &MailAccount,
        secret: &str,
        folder: &str,
        uid: u32,
        part_id: &str,
        max_bytes: usize,
    ) -> BackendResult<AttachmentContent> {
        imap_op!(account, secret, OP_TIMEOUT, |s| {
            let name = ops::open_folder(&mut s, folder, false).await?;
            let raw = ops::fetch_raw(&mut s, &name, uid).await?;
            let msg = parse::parse_raw(&raw.raw)?;
            let entry = parse::attachments_of(&msg)
                .into_iter()
                .find(|a| a.info.part_id == part_id)
                .ok_or_else(|| BackendError::NotFound(format!("attachment '{part_id}' not found in message {uid}")))?;
            let data = parse::attachment_bytes(&msg, entry.part_index).unwrap_or_default();
            if data.len() > max_bytes {
                return Err(BackendError::TooLarge(format!(
                    "attachment is {} bytes; the limit is {max_bytes}",
                    data.len()
                )));
            }
            Ok(AttachmentContent { info: entry.info, data: data.to_vec() })
        })
    }

    /// Appends a copy of a sent message to the Sent folder.
    async fn append_sent_copy(&self, account: &MailAccount, secret: &str, bytes: &[u8]) -> BackendResult<String> {
        imap_op!(account, secret, OP_TIMEOUT, |s| {
            let folders = ops::list_folders_basic(&mut s).await?;
            let sent = ops::require_special(&folders, SpecialUse::Sent, "Sent")?;
            ops::append(&mut s, &sent, "(\\Seen)", bytes).await?;
            Ok(sent)
        })
    }
}

fn collect_forward_attachments(msg: &mail_parser::Message<'_>) -> BackendResult<Vec<OutgoingAttachment>> {
    let mut total = 0usize;
    let mut out = Vec::new();
    for a in parse::attachments_of(msg) {
        let data = parse::attachment_bytes(msg, a.part_index).unwrap_or_default().to_vec();
        total += data.len();
        if total > compose::MAX_ATTACHMENT_TOTAL_BYTES {
            return Err(BackendError::TooLarge(format!(
                "the attachments to forward exceed {} MB",
                compose::MAX_ATTACHMENT_TOTAL_BYTES / 1024 / 1024
            )));
        }
        out.push(OutgoingAttachment {
            filename: a.info.filename.clone().unwrap_or_else(|| format!("attachment-{}", a.info.part_id)),
            content_type: a.info.content_type.clone(),
            data,
        });
    }
    Ok(out)
}

#[async_trait]
impl MailBackend for ImapSmtpBackend {
    async fn test_connection(&self, account: &MailAccount, secret: &str) -> BackendResult<ConnectionReport> {
        let started = Instant::now();
        let imap = async {
            imap_op!(account, secret, OP_TIMEOUT, |s| {
                let mailbox = s.examine("INBOX").await.map_err(error::map_imap)?;
                let caps = s.capabilities().await.map_err(error::map_imap)?;
                let mut extras = Vec::new();
                for cap in ["MOVE", "UIDPLUS", "SPECIAL-USE"] {
                    if ops::has_capability(&caps, cap) {
                        extras.push(cap);
                    }
                }
                let mut line = format!(
                    "IMAP ok ({}): {} messaggi in INBOX",
                    conn::security_label(account.imap_security),
                    mailbox.exists
                );
                if !extras.is_empty() {
                    line.push_str(&format!("; estensioni: {}", extras.join(", ")));
                }
                Ok(line)
            })
        };
        let smtp = async {
            if !account.can_send {
                return Ok("SMTP non provato: l'invio è disattivato per questo account".to_string());
            }
            let transport = smtp::transport(account, secret)?;
            match tokio::time::timeout(OP_TIMEOUT, transport.test_connection()).await {
                Err(_) => {
                    Err(BackendError::Timeout(format!("SMTP server {} did not answer in time", account.smtp_host)))
                }
                Ok(Err(e)) => Err(error::map_smtp(&e)),
                Ok(Ok(false)) => Err(BackendError::Network("the SMTP server did not accept the connection".into())),
                Ok(Ok(true)) => Ok(format!("SMTP ok ({})", conn::security_label(account.smtp_security))),
            }
        };
        let (imap_res, smtp_res) = tokio::join!(imap, smtp);
        match (imap_res, smtp_res) {
            (Ok(i), Ok(m)) => Ok(ConnectionReport {
                // Shown as is in the UI (like the WebDAV / Drive reports): Italian.
                message: "Connessione riuscita (IMAP e SMTP)".into(),
                latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                details: vec![i, m],
            }),
            (Err(e), Ok(_)) => Err(error::with_context(e, "IMAP")),
            (Ok(_), Err(e)) => Err(error::with_context(e, "SMTP")),
            (Err(i), Err(m)) => {
                let both = format!("IMAP: {}; SMTP: {}", error_text(&i), error_text(&m));
                Err(match i {
                    BackendError::AuthFailed(_) => BackendError::AuthFailed(both),
                    BackendError::Timeout(_) => BackendError::Timeout(both),
                    BackendError::Network(_) => BackendError::Network(both),
                    _ => BackendError::Other(both),
                })
            }
        }
    }

    async fn list_folders(&self, account: &MailAccount, secret: &str) -> BackendResult<Vec<MailFolder>> {
        imap_op!(account, secret, OP_TIMEOUT, |s| { ops::list_folders_with_counts(&mut s).await })
    }

    async fn search(&self, account: &MailAccount, secret: &str, query: &MailQuery) -> BackendResult<Vec<MailSummary>> {
        // validate before touching the network
        search::build_criteria(query)?;
        imap_op!(account, secret, OP_TIMEOUT, |s| {
            let name = ops::open_folder(&mut s, query.folder.as_deref().unwrap_or("INBOX"), false).await?;
            let uids = ops::search_uids(&mut s, query).await?;
            ops::fetch_summaries(&mut s, &name, &uids).await
        })
    }

    async fn fetch_summaries(
        &self,
        account: &MailAccount,
        secret: &str,
        folder: &str,
        uids: &[u32],
    ) -> BackendResult<Vec<MailSummary>> {
        if uids.len() > ops::MAX_UIDS_PER_CALL {
            return Err(BackendError::InvalidInput(format!("at most {} messages per call", ops::MAX_UIDS_PER_CALL)));
        }
        if uids.is_empty() {
            return Ok(Vec::new());
        }
        imap_op!(account, secret, OP_TIMEOUT, |s| {
            let name = ops::open_folder(&mut s, folder, false).await?;
            ops::fetch_summaries(&mut s, &name, uids).await
        })
    }

    async fn read(
        &self,
        account: &MailAccount,
        secret: &str,
        folder: &str,
        uid: u32,
        options: &ReadMailOptions,
    ) -> BackendResult<MailMessage> {
        imap_op!(account, secret, OP_TIMEOUT, |s| {
            let name = ops::open_folder(&mut s, folder, options.mark_seen).await?;
            let mut message = ops::read_message(&mut s, &name, uid, options).await?;
            if options.mark_seen && !message.summary.seen {
                ops::store_flags(&mut s, &search::uid_set(&[uid])?, true, "\\Seen").await?;
                message.summary.seen = true;
            }
            Ok(message)
        })
    }

    async fn prepare_reply(
        &self,
        account: &MailAccount,
        secret: &str,
        request: &ReplyRequest,
    ) -> BackendResult<OutgoingMail> {
        imap_op!(account, secret, OP_TIMEOUT, |s| {
            let name = ops::open_folder(&mut s, &request.folder, false).await?;
            let raw = ops::fetch_raw(&mut s, &name, request.uid).await?;
            let msg = parse::parse_raw(&raw.raw)?;
            let options = ReadMailOptions { include_html: false, max_body_chars: 100_000, mark_seen: false };
            let original = parse::full_message(&msg, &raw.meta, &options);
            let attachments = if request.mode == ReplyMode::Forward && request.include_attachments {
                collect_forward_attachments(&msg)?
            } else {
                Vec::new()
            };
            let mail = compose::compose_reply(&original, request, &compose::own_address(account), attachments)?;
            compose::validate_outgoing(&mail, account)?;
            Ok(mail)
        })
    }

    async fn send(&self, account: &MailAccount, secret: &str, mail: &OutgoingMail) -> BackendResult<SendReceipt> {
        if !account.can_send {
            return Err(BackendError::ReadOnly(format!("sending is disabled for the account '{}'", account.name)));
        }
        compose::validate_outgoing(mail, account)?;
        // The message is sent exactly as given (and as approved): the engine already added the
        // signature when it was asked for.
        let message_id = compose::new_message_id(&account.email);
        let date = SystemTime::now();
        let message =
            compose::build_message(mail, &BuildOptions { message_id: message_id.clone(), date, keep_bcc: false })?;
        let wire = message.formatted();
        let transport = smtp::transport(account, secret)?;
        match tokio::time::timeout(SEND_TIMEOUT, transport.send(message)).await {
            Err(_) => {
                return Err(BackendError::Timeout(format!(
                    "the SMTP server {} did not accept the message in time; it may or may not have been sent",
                    account.smtp_host.trim()
                )));
            }
            Ok(Err(e)) => return Err(error::map_smtp_send(&e)),
            Ok(Ok(_)) => {}
        }
        let accepted = compose::envelope_recipients(mail);

        // The message is gone: copying it to Sent is best effort and must never fail the call.
        let saved_to = if smtp::server_saves_sent_copy(account) || secret.is_empty() {
            None
        } else {
            let copy = if mail.bcc.is_empty() {
                Some(wire)
            } else {
                compose::build_message(mail, &BuildOptions { message_id: message_id.clone(), date, keep_bcc: true })
                    .ok()
                    .map(|m| m.formatted())
            };
            match copy {
                Some(bytes) => match self.append_sent_copy(account, secret, &bytes).await {
                    Ok(folder) => Some(folder),
                    Err(e) => {
                        tracing::warn!(account = %account.name, error = %e, "message sent but the copy in Sent could not be saved");
                        None
                    }
                },
                None => None,
            }
        };
        Ok(SendReceipt { message_id, accepted, saved_to })
    }

    async fn save_draft(
        &self,
        account: &MailAccount,
        secret: &str,
        mail: &OutgoingMail,
    ) -> BackendResult<DraftReceipt> {
        compose::validate_draft(mail, account)?;
        let message_id = compose::new_message_id(&account.email);
        let message = compose::build_message(
            mail,
            &BuildOptions { message_id: message_id.clone(), date: SystemTime::now(), keep_bcc: true },
        )?;
        let bytes = message.formatted();
        imap_op!(account, secret, OP_TIMEOUT, |s| {
            let folders = ops::list_folders_basic(&mut s).await?;
            let drafts = ops::require_special(&folders, SpecialUse::Drafts, "Drafts")?;
            ops::append(&mut s, &drafts, "(\\Draft \\Seen)", &bytes).await?;
            // best effort: learn the UID of the stored draft
            let uid = match ops::open_folder(&mut s, &drafts, false).await {
                Ok(_) => ops::find_uid_by_message_id(&mut s, &message_id).await.unwrap_or(None),
                Err(_) => None,
            };
            Ok(DraftReceipt { folder: drafts, uid, message_id: message_id.clone() })
        })
    }

    async fn move_messages(
        &self,
        account: &MailAccount,
        secret: &str,
        folder: &str,
        uids: &[u32],
        destination: &str,
    ) -> BackendResult<MoveReceipt> {
        search::uid_set(uids)?;
        imap_op!(account, secret, OP_TIMEOUT, |s| {
            let folders = ops::list_folders_basic(&mut s).await?;
            let dest = resolve_folder(&folders, destination)
                .ok_or_else(|| BackendError::NotFound(format!("destination folder '{destination}' does not exist")))?
                .name
                .clone();
            // Use the server's own name so the comparison below is not fooled by case.
            let source = ops::open_folder(&mut s, &ops::canonical_folder_name(&folders, folder), true).await?;
            if source == dest {
                return Err(BackendError::InvalidInput("the source and destination folders are the same".into()));
            }
            let existing = ops::existing_uids(&mut s, uids).await?;
            if existing.is_empty() {
                return Err(BackendError::NotFound(format!("none of the messages exist in '{source}'")));
            }
            let caps = s.capabilities().await.map_err(error::map_imap)?;
            ops::move_uids(&mut s, &existing, &dest, &caps).await?;
            Ok(MoveReceipt { moved: existing.len() as u32, destination: dest })
        })
    }

    async fn set_flags(
        &self,
        account: &MailAccount,
        secret: &str,
        folder: &str,
        uids: &[u32],
        change: &FlagChange,
    ) -> BackendResult<()> {
        if change.seen.is_none() && change.flagged.is_none() {
            return Err(BackendError::InvalidInput("no flag change requested".into()));
        }
        search::uid_set(uids)?;
        imap_op!(account, secret, OP_TIMEOUT, |s| {
            ops::open_folder(&mut s, folder, true).await?;
            let existing = ops::existing_uids(&mut s, uids).await?;
            if existing.is_empty() {
                return Err(BackendError::NotFound("none of the messages exist in the folder".into()));
            }
            let set = search::uid_set(&existing)?;
            if let Some(seen) = change.seen {
                ops::store_flags(&mut s, &set, seen, "\\Seen").await?;
            }
            if let Some(flagged) = change.flagged {
                ops::store_flags(&mut s, &set, flagged, "\\Flagged").await?;
            }
            Ok(())
        })
    }

    async fn delete_messages(
        &self,
        account: &MailAccount,
        secret: &str,
        folder: &str,
        uids: &[u32],
    ) -> BackendResult<DeleteReceipt> {
        search::uid_set(uids)?;
        imap_op!(account, secret, OP_TIMEOUT, |s| {
            let folders = ops::list_folders_basic(&mut s).await?;
            // Same resolution as `delete_target`, which the approval preview shows.
            let (source, trash) = ops::delete_target(&folders, folder)?;
            let source = ops::open_folder(&mut s, &source, true).await?;
            let existing = ops::existing_uids(&mut s, uids).await?;
            if existing.is_empty() {
                return Err(BackendError::NotFound(format!("none of the messages exist in '{source}'")));
            }
            let caps = s.capabilities().await.map_err(error::map_imap)?;
            if source == trash {
                // already in the Trash: this is the permanent deletion
                let set = search::uid_set(&existing)?;
                ops::store_flags(&mut s, &set, true, "\\Deleted").await?;
                if !ops::expunge_uids(&mut s, &existing, &caps).await? {
                    return Err(BackendError::Other(format!(
                        "the messages were marked as deleted in '{trash}' but not removed for good: the server \
                         lacks UIDPLUS and other messages there are also marked as deleted"
                    )));
                }
            } else {
                ops::move_uids(&mut s, &existing, &trash, &caps).await?;
            }
            Ok(DeleteReceipt { deleted: existing.len() as u32, trash_folder: trash })
        })
    }

    async fn delete_target(&self, account: &MailAccount, secret: &str, folder: &str) -> BackendResult<DeleteTarget> {
        imap_op!(account, secret, OP_TIMEOUT, |s| {
            let folders = ops::list_folders_basic(&mut s).await?;
            let (source, trash) = ops::delete_target(&folders, folder)?;
            Ok(DeleteTarget { permanent: source == trash, folder: source, trash_folder: trash })
        })
    }
}

fn error_text(e: &BackendError) -> String {
    match e {
        BackendError::AuthFailed(m)
        | BackendError::NotFound(m)
        | BackendError::PermissionDenied(m)
        | BackendError::ReadOnly(m)
        | BackendError::PathEscapesRoot(m)
        | BackendError::AlreadyExists(m)
        | BackendError::Timeout(m)
        | BackendError::Network(m)
        | BackendError::InvalidInput(m)
        | BackendError::TooLarge(m)
        | BackendError::Unsupported(m)
        | BackendError::Protocol(m)
        | BackendError::Secret(m)
        | BackendError::Other(m) => m.clone(),
    }
}
