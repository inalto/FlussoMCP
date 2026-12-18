//! Backend traits (DESIGN.md section 7) and their request/response types.
//!
//! Backends are stateless per account: each call receives the configuration
//! ([`MailAccount`] / [`Folder`]) and the already decrypted secret. Every network
//! operation must apply a timeout and map failures to a meaningful [`BackendError`].
//!
//! - `flusso-mail` implements [`MailBackend`] (IMAP + SMTP).
//! - `flusso-files` implements [`StorageBackend`] for every [`crate::models::FolderProvider`]
//!   (one implementation dispatching on `folder.provider()`).

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::models::{Folder, MailAccount, MailAddress};
use crate::util::Timestamp;

/// Default timeout backends should apply to a single network operation.
pub const DEFAULT_NETWORK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

// ---------------------------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------------------------

/// Error shared by all backends. Messages are user meaningful and never contain secrets.
/// JSON: `{"code":"not_found","detail":"..."}`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[serde(tag = "code", content = "detail", rename_all = "snake_case")]
pub enum BackendError {
    /// Wrong credentials, expired/revoked OAuth token.
    #[error("authentication failed: {0}")]
    AuthFailed(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("permission denied: {0}")]
    PermissionDenied(String),
    /// The folder or account is read only (`access = read`, `can_send = false`).
    #[error("read only: {0}")]
    ReadOnly(String),
    /// `..`, absolute path or symlink leaving the configured root.
    #[error("path escapes the folder root: {0}")]
    PathEscapesRoot(String),
    #[error("already exists: {0}")]
    AlreadyExists(String),
    #[error("operation timed out: {0}")]
    Timeout(String),
    /// DNS, TLS, connection refused...
    #[error("network error: {0}")]
    Network(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("too large: {0}")]
    TooLarge(String),
    #[error("not supported: {0}")]
    Unsupported(String),
    /// Unexpected server answer (IMAP/WebDAV/Drive protocol error).
    #[error("protocol error: {0}")]
    Protocol(String),
    /// The credential is missing (no secret stored) or cannot be saved.
    #[error("credential problem: {0}")]
    Secret(String),
    #[error("{0}")]
    Other(String),
}

impl BackendError {
    /// Stable snake_case code (same as the serde tag).
    pub fn code(&self) -> &'static str {
        match self {
            Self::AuthFailed(_) => "auth_failed",
            Self::NotFound(_) => "not_found",
            Self::PermissionDenied(_) => "permission_denied",
            Self::ReadOnly(_) => "read_only",
            Self::PathEscapesRoot(_) => "path_escapes_root",
            Self::AlreadyExists(_) => "already_exists",
            Self::Timeout(_) => "timeout",
            Self::Network(_) => "network",
            Self::InvalidInput(_) => "invalid_input",
            Self::TooLarge(_) => "too_large",
            Self::Unsupported(_) => "unsupported",
            Self::Protocol(_) => "protocol",
            Self::Secret(_) => "secret",
            Self::Other(_) => "other",
        }
    }

    /// Whether retrying later may succeed.
    pub fn is_transient(&self) -> bool {
        matches!(self, Self::Timeout(_) | Self::Network(_))
    }
}

pub type BackendResult<T> = Result<T, BackendError>;

/// Successful connection test.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionReport {
    pub message: String,
    pub latency_ms: u64,
    /// Extra lines, e.g. "IMAP ok (TLS)", "SMTP ok (STARTTLS)", "42 GB free".
    pub details: Vec<String>,
}

// ---------------------------------------------------------------------------------------------
// Mail
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpecialUse {
    Inbox,
    Sent,
    Drafts,
    Trash,
    Junk,
    Archive,
    All,
    Flagged,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailFolder {
    /// Full IMAP name (what tools pass back as `folder`).
    pub name: String,
    pub delimiter: Option<String>,
    pub special_use: Option<SpecialUse>,
    pub total: Option<u32>,
    pub unseen: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailQuery {
    /// Folder name; `None` = INBOX.
    #[serde(default)]
    pub folder: Option<String>,
    /// Full text (subject or body).
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub subject: Option<String>,
    /// Messages on or after this date (`YYYY-MM-DD`).
    #[serde(default)]
    pub since: Option<chrono::NaiveDate>,
    /// Messages strictly before this date.
    #[serde(default)]
    pub before: Option<chrono::NaiveDate>,
    #[serde(default)]
    pub unseen_only: bool,
    #[serde(default)]
    pub flagged_only: bool,
    /// Max results, newest first. Backends cap it at 200.
    pub limit: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailSummary {
    pub folder: String,
    pub uid: u32,
    pub message_id: Option<String>,
    pub subject: String,
    pub from: Option<MailAddress>,
    pub to: Vec<MailAddress>,
    pub date: Option<Timestamp>,
    pub seen: bool,
    pub flagged: bool,
    pub has_attachments: bool,
    pub size: Option<u64>,
    /// First ~200 characters of the text body, if cheaply available.
    pub snippet: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentInfo {
    /// IMAP body part id (e.g. `2`, `1.2`).
    pub part_id: String,
    pub filename: Option<String>,
    pub content_type: String,
    pub size: Option<u64>,
    pub inline: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadMailOptions {
    /// Include the sanitized HTML body.
    pub include_html: bool,
    /// Truncate bodies to this many characters.
    pub max_body_chars: usize,
    /// Mark as seen when reading (default false: reading must not change state).
    pub mark_seen: bool,
}

impl Default for ReadMailOptions {
    fn default() -> Self {
        Self { include_html: false, max_body_chars: 100_000, mark_seen: false }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailMessage {
    #[serde(flatten)]
    pub summary: MailSummary,
    pub cc: Vec<MailAddress>,
    pub bcc: Vec<MailAddress>,
    pub reply_to: Vec<MailAddress>,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    pub body_text: Option<String>,
    /// Sanitized (scripts, remote content and event handlers removed).
    pub body_html: Option<String>,
    pub body_truncated: bool,
    pub attachments: Vec<AttachmentInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutgoingAttachment {
    pub filename: String,
    pub content_type: String,
    #[serde(with = "crate::util::b64")]
    pub data: Vec<u8>,
}

/// A fully specified message. `from` is filled by the engine from the account
/// (`display_name` + `email`); backends must refuse a different sender address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutgoingMail {
    pub from: MailAddress,
    pub to: Vec<MailAddress>,
    #[serde(default)]
    pub cc: Vec<MailAddress>,
    #[serde(default)]
    pub bcc: Vec<MailAddress>,
    #[serde(default)]
    pub reply_to: Vec<MailAddress>,
    pub subject: String,
    pub body_text: String,
    #[serde(default)]
    pub body_html: Option<String>,
    #[serde(default)]
    pub in_reply_to: Option<String>,
    #[serde(default)]
    pub references: Vec<String>,
    #[serde(default)]
    pub attachments: Vec<OutgoingAttachment>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplyMode {
    Reply,
    ReplyAll,
    Forward,
}

/// Input of [`MailBackend::prepare_reply`]: the backend fetches the original and builds
/// recipients, `Re:`/`Fwd:` subject, threading headers and the quoted original.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplyRequest {
    pub folder: String,
    pub uid: u32,
    pub mode: ReplyMode,
    /// The new text written by the AI (placed above the quote).
    pub body_text: String,
    #[serde(default)]
    pub body_html: Option<String>,
    /// Extra / forward recipients.
    #[serde(default)]
    pub to: Vec<MailAddress>,
    #[serde(default)]
    pub cc: Vec<MailAddress>,
    #[serde(default)]
    pub bcc: Vec<MailAddress>,
    /// Quote the original message (default true).
    pub quote_original: bool,
    /// For forward: attach the original attachments.
    pub include_attachments: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendReceipt {
    pub message_id: String,
    pub accepted: Vec<String>,
    /// Folder where a copy was appended (`None` if the server stores it itself or no Sent folder).
    pub saved_to: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftReceipt {
    pub folder: String,
    pub uid: Option<u32>,
    pub message_id: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlagChange {
    /// `Some(true)` = mark read, `Some(false)` = mark unread.
    #[serde(default)]
    pub seen: Option<bool>,
    /// Important / starred.
    #[serde(default)]
    pub flagged: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveReceipt {
    pub moved: u32,
    pub destination: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteReceipt {
    pub deleted: u32,
    /// Trash folder used (messages are moved there, not expunged).
    pub trash_folder: String,
}

/// Where [`MailBackend::delete_messages`] puts the messages of a folder (shown in the approval
/// preview before anything is deleted).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteTarget {
    /// The source folder, with the server's own name.
    pub folder: String,
    /// The account's Trash folder.
    pub trash_folder: String,
    /// The source is the Trash itself: the messages are removed for good (expunged).
    pub permanent: bool,
}

/// Email backend. `secret` is the account password (empty string if none stored).
#[async_trait]
pub trait MailBackend: Send + Sync {
    /// Logs in to IMAP and SMTP (no message sent).
    async fn test_connection(&self, account: &MailAccount, secret: &str) -> BackendResult<ConnectionReport>;
    async fn list_folders(&self, account: &MailAccount, secret: &str) -> BackendResult<Vec<MailFolder>>;
    async fn search(&self, account: &MailAccount, secret: &str, query: &MailQuery) -> BackendResult<Vec<MailSummary>>;
    /// Summaries of specific messages (used to build previews of move/flag/delete).
    async fn fetch_summaries(
        &self,
        account: &MailAccount,
        secret: &str,
        folder: &str,
        uids: &[u32],
    ) -> BackendResult<Vec<MailSummary>>;
    async fn read(
        &self,
        account: &MailAccount,
        secret: &str,
        folder: &str,
        uid: u32,
        options: &ReadMailOptions,
    ) -> BackendResult<MailMessage>;
    /// Builds (without sending) the reply / reply-all / forward of a message.
    async fn prepare_reply(
        &self,
        account: &MailAccount,
        secret: &str,
        request: &ReplyRequest,
    ) -> BackendResult<OutgoingMail>;
    /// Sends via SMTP and appends a copy to the Sent folder when needed.
    async fn send(&self, account: &MailAccount, secret: &str, mail: &OutgoingMail) -> BackendResult<SendReceipt>;
    /// IMAP APPEND to the Drafts folder with `\Draft`.
    async fn save_draft(&self, account: &MailAccount, secret: &str, mail: &OutgoingMail)
    -> BackendResult<DraftReceipt>;
    async fn move_messages(
        &self,
        account: &MailAccount,
        secret: &str,
        folder: &str,
        uids: &[u32],
        destination: &str,
    ) -> BackendResult<MoveReceipt>;
    async fn set_flags(
        &self,
        account: &MailAccount,
        secret: &str,
        folder: &str,
        uids: &[u32],
        change: &FlagChange,
    ) -> BackendResult<()>;
    /// Moves messages to the Trash folder; when `folder` is the Trash itself they are removed
    /// for good (see [`MailBackend::delete_target`]).
    async fn delete_messages(
        &self,
        account: &MailAccount,
        secret: &str,
        folder: &str,
        uids: &[u32],
    ) -> BackendResult<DeleteReceipt>;
    /// What a deletion from `folder` would do, resolved exactly like `delete_messages`:
    /// `NotFound` when the folder or the account's Trash does not exist.
    async fn delete_target(&self, account: &MailAccount, secret: &str, folder: &str) -> BackendResult<DeleteTarget>;
}

// ---------------------------------------------------------------------------------------------
// Storage
// ---------------------------------------------------------------------------------------------

/// Receives a refreshed credential (e.g. a new Google access/refresh token JSON) that must be
/// persisted. The backend calls it as soon as the credential changes, even if the operation
/// later fails. Implemented by [`crate::secrets::VaultSecretSink`].
pub trait SecretSink: Send + Sync {
    fn update_secret(&self, new_secret: &str) -> BackendResult<()>;
}

/// A sink that drops updates (local folders, tests).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoopSecretSink;

impl SecretSink for NoopSecretSink {
    fn update_secret(&self, _new_secret: &str) -> BackendResult<()> {
        Ok(())
    }
}

/// Everything a storage call needs about the folder.
#[derive(Clone, Copy)]
pub struct StorageCtx<'a> {
    pub folder: &'a Folder,
    /// Decrypted credential: WebDAV password, or the Google tokens JSON
    /// (format owned by `flusso-files`). `None` for local folders.
    pub secret: Option<&'a str>,
    pub secret_sink: &'a dyn SecretSink,
}

impl std::fmt::Debug for StorageCtx<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StorageCtx")
            .field("folder", &self.folder.id)
            .field("secret", &self.secret.map(|_| "<redacted>"))
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    File,
    Dir,
}

/// A file or directory. `path` is relative to the folder root, `/` separated, no leading `/`
/// (`""` = the root itself).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub path: String,
    pub name: String,
    pub kind: FileKind,
    pub size: Option<u64>,
    pub modified: Option<Timestamp>,
    pub mime: Option<String>,
}

/// Alias used for `stat` results.
pub type FileStat = FileEntry;

/// Raw content returned by [`StorageBackend::read`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileBytes {
    pub entry: FileEntry,
    pub data: Vec<u8>,
    /// `data` holds only the first `max_bytes` bytes.
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentEncoding {
    Utf8,
    Base64,
}

/// File content as returned to the AI by `files_read`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileContent {
    pub path: String,
    pub size: Option<u64>,
    pub modified: Option<Timestamp>,
    pub mime: Option<String>,
    pub encoding: ContentEncoding,
    pub content: String,
    pub truncated: bool,
}

impl FileContent {
    /// UTF-8 text when the bytes are valid UTF-8 without NUL (a multi-byte character cut by a
    /// truncated read is dropped), base64 otherwise. Returns `None` for binary data when
    /// `allow_base64` is false (the engine then tells the AI to ask for base64 explicitly).
    pub fn from_bytes(bytes: &FileBytes, allow_base64: bool) -> Option<Self> {
        let (encoding, content) = match std::str::from_utf8(&bytes.data) {
            Ok(s) if !s.contains('\0') => (ContentEncoding::Utf8, s.to_owned()),
            // A truncated read may cut a multi-byte character: keep the valid prefix.
            Err(e) if bytes.truncated && e.error_len().is_none() => {
                let valid = &bytes.data[..e.valid_up_to()];
                (ContentEncoding::Utf8, String::from_utf8_lossy(valid).into_owned())
            }
            _ if allow_base64 => (ContentEncoding::Base64, crate::util::b64_encode(&bytes.data)),
            _ => return None,
        };
        Some(Self {
            path: bytes.entry.path.clone(),
            size: bytes.entry.size,
            modified: bytes.entry.modified,
            mime: bytes.entry.mime.clone(),
            encoding,
            content,
            truncated: bytes.truncated,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileSearchQuery {
    /// Directory to search in (relative, `""` = root).
    #[serde(default)]
    pub path: String,
    /// Case-insensitive substring of the name (and of the content if `content`).
    pub query: String,
    /// Also search inside text files (local folders only; others may return `Unsupported`
    /// or ignore it).
    #[serde(default)]
    pub content: bool,
    pub max_results: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileSearchHit {
    pub entry: FileEntry,
    /// 1-based line of the first content match.
    pub line: Option<u32>,
    pub snippet: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriteOptions {
    /// Replace an existing file (otherwise `AlreadyExists`).
    pub overwrite: bool,
    /// Create missing parent directories.
    pub create_parents: bool,
}

/// Storage backend for local / WebDAV / Google Drive folders. All paths are relative to the
/// folder root and must be validated with [`normalize_rel_path`]; implementations must also
/// refuse symlinks that resolve outside the root (local). Write operations must refuse
/// read-only folders with [`BackendError::ReadOnly`] as a second line of defence.
#[async_trait]
pub trait StorageBackend: Send + Sync {
    async fn test_connection(&self, ctx: &StorageCtx<'_>) -> BackendResult<ConnectionReport>;
    /// Direct children of a directory, directories first then by name.
    async fn list(&self, ctx: &StorageCtx<'_>, path: &str) -> BackendResult<Vec<FileEntry>>;
    /// `Ok(None)` if the path does not exist.
    async fn stat(&self, ctx: &StorageCtx<'_>, path: &str) -> BackendResult<Option<FileStat>>;
    /// Reads at most `max_bytes` bytes.
    async fn read(&self, ctx: &StorageCtx<'_>, path: &str, max_bytes: u64) -> BackendResult<FileBytes>;
    async fn search(&self, ctx: &StorageCtx<'_>, query: &FileSearchQuery) -> BackendResult<Vec<FileSearchHit>>;
    async fn write(
        &self,
        ctx: &StorageCtx<'_>,
        path: &str,
        data: &[u8],
        options: &WriteOptions,
    ) -> BackendResult<FileEntry>;
    async fn mkdir(&self, ctx: &StorageCtx<'_>, path: &str, parents: bool) -> BackendResult<FileEntry>;
    /// Rename / move within the same root.
    async fn rename(&self, ctx: &StorageCtx<'_>, from: &str, to: &str, overwrite: bool) -> BackendResult<FileEntry>;
    /// Deletes a file, or a directory (`recursive` required if not empty).
    async fn delete(&self, ctx: &StorageCtx<'_>, path: &str, recursive: bool) -> BackendResult<()>;
}

// ---------------------------------------------------------------------------------------------
// Path safety
// ---------------------------------------------------------------------------------------------

/// Normalizes a user/AI supplied path relative to a folder root.
///
/// Accepts `/` or `\` separators, drops `.` and empty segments. Rejects absolute paths
/// (`/x`, `\x`, `C:\x`, `\\server`), any `..` segment, NUL and other control characters.
/// Returns `""` for the root (`""`, `"."`, `"./"`).
pub fn normalize_rel_path(input: &str) -> BackendResult<String> {
    if input.chars().any(|c| c.is_control()) {
        return Err(BackendError::InvalidInput("path contains control characters".into()));
    }
    let unified = input.replace('\\', "/");
    if unified.starts_with('/') {
        return Err(BackendError::PathEscapesRoot(format!("absolute paths are not allowed: {input}")));
    }
    let bytes = unified.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return Err(BackendError::PathEscapesRoot(format!("absolute paths are not allowed: {input}")));
    }
    let mut parts: Vec<&str> = Vec::new();
    for seg in unified.split('/') {
        match seg {
            "" | "." => continue,
            ".." => return Err(BackendError::PathEscapesRoot(format!("'..' is not allowed: {input}"))),
            s => parts.push(s),
        }
    }
    Ok(parts.join("/"))
}

/// Joins two relative paths (both already normalized).
pub fn join_rel_path(base: &str, child: &str) -> String {
    match (base.is_empty(), child.is_empty()) {
        (true, _) => child.to_owned(),
        (_, true) => base.to_owned(),
        _ => format!("{base}/{child}"),
    }
}

/// Parent of a normalized relative path (`""` for top-level entries and the root).
pub fn parent_rel_path(path: &str) -> &str {
    path.rsplit_once('/').map(|(p, _)| p).unwrap_or("")
}

/// Last segment of a normalized relative path.
pub fn file_name_of(path: &str) -> &str {
    path.rsplit_once('/').map(|(_, n)| n).unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_paths() {
        assert_eq!(normalize_rel_path("").unwrap(), "");
        assert_eq!(normalize_rel_path(".").unwrap(), "");
        assert_eq!(normalize_rel_path("a/./b//c/").unwrap(), "a/b/c");
        assert_eq!(normalize_rel_path("a\\b").unwrap(), "a/b");
        for bad in ["/etc/passwd", "\\x", "C:\\x", "c:/x", "a/../b", "..", "\\\\srv\\share"] {
            assert!(matches!(normalize_rel_path(bad), Err(BackendError::PathEscapesRoot(_))), "{bad} must be rejected");
        }
        assert!(matches!(normalize_rel_path("a\0b"), Err(BackendError::InvalidInput(_))));
        assert_eq!(join_rel_path("", "x"), "x");
        assert_eq!(join_rel_path("a", "x"), "a/x");
        assert_eq!(parent_rel_path("a/b/c"), "a/b");
        assert_eq!(parent_rel_path("a"), "");
        assert_eq!(file_name_of("a/b.txt"), "b.txt");
    }

    #[test]
    fn backend_error_json() {
        let e = BackendError::NotFound("x.txt".into());
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v, serde_json::json!({"code":"not_found","detail":"x.txt"}));
        assert_eq!(e.code(), "not_found");
    }

    #[test]
    fn file_content_from_bytes() {
        let entry = FileEntry {
            path: "a.txt".into(),
            name: "a.txt".into(),
            kind: FileKind::File,
            size: Some(3),
            modified: None,
            mime: None,
        };
        let text = FileBytes { entry: entry.clone(), data: b"ciao".to_vec(), truncated: false };
        assert_eq!(FileContent::from_bytes(&text, false).unwrap().encoding, ContentEncoding::Utf8);
        let bin = FileBytes { entry: entry.clone(), data: vec![0xff, 0x00, 0x12], truncated: false };
        assert!(FileContent::from_bytes(&bin, false).is_none());
        assert_eq!(FileContent::from_bytes(&bin, true).unwrap().encoding, ContentEncoding::Base64);
        // "è" is 2 bytes; a truncated read cutting it in half stays text
        let cut = FileBytes { entry, data: "caffè".as_bytes()[..5].to_vec(), truncated: true };
        assert_eq!(FileContent::from_bytes(&cut, false).unwrap().content, "caff");
    }
}
