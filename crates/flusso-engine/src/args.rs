//! Typed tool arguments. Every struct mirrors the JSON Schema in [`crate::catalog`]
//! (`deny_unknown_fields` = `additionalProperties: false`) and adds semantic validation.

use chrono::NaiveDate;
use flusso_core::backend::{ReplyMode, normalize_rel_path};
use flusso_core::models::MailAddress;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::error::ToolError;

/// Largest file `files_write` accepts (decoded bytes).
pub const MAX_WRITE_BYTES: usize = 10 * 1024 * 1024;
/// Longest subject accepted.
const MAX_SUBJECT_CHARS: usize = 998;
/// Longest mail body accepted (characters). The approval preview shows the whole body (it is
/// never cut, so nothing can hide below the cut), which keeps this bound modest.
const MAX_BODY_CHARS: usize = 500_000;

/// Parses arguments into a typed struct with a readable error for the model.
pub fn parse<T: DeserializeOwned>(args: &Value) -> Result<T, ToolError> {
    let v = if args.is_null() { Value::Object(Default::default()) } else { args.clone() };
    if !v.is_object() {
        return Err(ToolError::invalid("arguments must be a JSON object"));
    }
    serde_json::from_value(v).map_err(|e| ToolError::invalid(format!("invalid arguments: {e}")))
}

fn default_true() -> bool {
    true
}

fn default_inbox() -> String {
    "INBOX".into()
}

// ---------------------------------------------------------------------------------------------
// Addresses
// ---------------------------------------------------------------------------------------------

/// `"a@b.it"`, `"Name <a@b.it>"` or `{"name": "...", "email": "..."}`.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum AddressArg {
    Text(String),
    Object {
        #[serde(default)]
        name: Option<String>,
        email: String,
    },
}

fn valid_email(s: &str) -> bool {
    let Some((local, domain)) = s.rsplit_once('@') else { return false };
    !local.is_empty()
        && !domain.is_empty()
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !s.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | ',' | ';' | '"'))
}

impl AddressArg {
    pub fn to_address(&self) -> Result<MailAddress, ToolError> {
        let (name, email) = match self {
            Self::Text(t) => {
                let t = t.trim();
                match (t.rfind('<'), t.ends_with('>')) {
                    (Some(i), true) => {
                        let name = t[..i].trim().trim_matches('"').trim();
                        (Some(name.to_owned()).filter(|n| !n.is_empty()), t[i + 1..t.len() - 1].trim().to_owned())
                    }
                    _ => (None, t.to_owned()),
                }
            }
            Self::Object { name, email } => {
                (name.as_deref().map(str::trim).filter(|n| !n.is_empty()).map(str::to_owned), email.trim().to_owned())
            }
        };
        if !valid_email(&email) {
            return Err(ToolError::invalid(format!("'{email}' is not a valid email address")));
        }
        if name.as_deref().is_some_and(|n| n.chars().any(char::is_control)) {
            return Err(ToolError::invalid("address names cannot contain control characters"));
        }
        Ok(MailAddress { name, email })
    }
}

pub fn addresses(list: &[AddressArg]) -> Result<Vec<MailAddress>, ToolError> {
    list.iter().map(AddressArg::to_address).collect()
}

fn check_subject(subject: &str) -> Result<(), ToolError> {
    if subject.chars().any(|c| c == '\r' || c == '\n') {
        return Err(ToolError::invalid("the subject cannot contain line breaks"));
    }
    if subject.chars().count() > MAX_SUBJECT_CHARS {
        return Err(ToolError::invalid("the subject is too long"));
    }
    Ok(())
}

fn check_body(body: &str) -> Result<(), ToolError> {
    if body.chars().count() > MAX_BODY_CHARS {
        return Err(ToolError::invalid(format!("the body is too long (at most {MAX_BODY_CHARS} characters)")));
    }
    Ok(())
}

fn check_uids(uids: &[u32]) -> Result<(), ToolError> {
    if uids.is_empty() {
        return Err(ToolError::invalid("uids must contain at least one message UID"));
    }
    if uids.len() > 500 {
        return Err(ToolError::invalid("at most 500 messages per call"));
    }
    if uids.contains(&0) {
        return Err(ToolError::invalid("message UIDs start at 1"));
    }
    Ok(())
}

fn check_mail_folder(name: &str, what: &str) -> Result<(), ToolError> {
    if name.trim().is_empty() {
        return Err(ToolError::invalid(format!("{what} cannot be empty")));
    }
    if name.chars().any(char::is_control) {
        return Err(ToolError::invalid(format!("{what} contains control characters")));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Mail
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoArgs {}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountArgs {
    pub account: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MailSearchArgs {
    pub account: String,
    #[serde(default = "default_inbox")]
    pub folder: String,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub since: Option<NaiveDate>,
    #[serde(default)]
    pub before: Option<NaiveDate>,
    #[serde(default)]
    pub unread_only: bool,
    #[serde(default)]
    pub flagged_only: bool,
    #[serde(default)]
    pub limit: Option<u32>,
}

impl MailSearchArgs {
    pub fn validate(&self) -> Result<(), ToolError> {
        check_mail_folder(&self.folder, "folder")?;
        if let (Some(s), Some(b)) = (self.since, self.before)
            && s >= b
        {
            return Err(ToolError::invalid("since must be before 'before'"));
        }
        if self.limit.is_some_and(|l| l == 0 || l > 100) {
            return Err(ToolError::invalid("limit must be between 1 and 100"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MailReadArgs {
    pub account: String,
    #[serde(default = "default_inbox")]
    pub folder: String,
    pub uid: u32,
    #[serde(default)]
    pub include_html: bool,
    #[serde(default)]
    pub max_body_chars: Option<usize>,
}

/// `mail_send` and `mail_save_draft`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MailComposeArgs {
    pub account: String,
    #[serde(default)]
    pub to: Vec<AddressArg>,
    #[serde(default)]
    pub cc: Vec<AddressArg>,
    #[serde(default)]
    pub bcc: Vec<AddressArg>,
    #[serde(default)]
    pub reply_to: Vec<AddressArg>,
    pub subject: String,
    pub body: String,
    #[serde(default)]
    pub body_html: Option<String>,
    #[serde(default = "default_true")]
    pub include_signature: bool,
}

impl MailComposeArgs {
    pub fn validate(&self, needs_recipient: bool) -> Result<(), ToolError> {
        if needs_recipient && self.to.is_empty() {
            return Err(ToolError::invalid("at least one recipient in 'to' is required"));
        }
        if self.to.len() + self.cc.len() + self.bcc.len() > 100 {
            return Err(ToolError::invalid("too many recipients (max 100)"));
        }
        check_subject(&self.subject)?;
        check_body(&self.body)?;
        if let Some(h) = &self.body_html {
            check_body(h)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReplyModeArg {
    #[default]
    Reply,
    ReplyAll,
    Forward,
}

impl From<ReplyModeArg> for ReplyMode {
    fn from(m: ReplyModeArg) -> Self {
        match m {
            ReplyModeArg::Reply => Self::Reply,
            ReplyModeArg::ReplyAll => Self::ReplyAll,
            ReplyModeArg::Forward => Self::Forward,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MailReplyArgs {
    pub account: String,
    #[serde(default = "default_inbox")]
    pub folder: String,
    pub uid: u32,
    #[serde(default)]
    pub mode: ReplyModeArg,
    pub body: String,
    #[serde(default)]
    pub body_html: Option<String>,
    #[serde(default)]
    pub to: Vec<AddressArg>,
    #[serde(default)]
    pub cc: Vec<AddressArg>,
    #[serde(default)]
    pub bcc: Vec<AddressArg>,
    #[serde(default = "default_true")]
    pub quote_original: bool,
    #[serde(default = "default_true")]
    pub include_attachments: bool,
    #[serde(default = "default_true")]
    pub include_signature: bool,
}

impl MailReplyArgs {
    pub fn validate(&self) -> Result<(), ToolError> {
        check_mail_folder(&self.folder, "folder")?;
        if self.uid == 0 {
            return Err(ToolError::invalid("message UIDs start at 1"));
        }
        if self.mode == ReplyModeArg::Forward && self.to.is_empty() {
            return Err(ToolError::invalid("forward needs at least one recipient in 'to'"));
        }
        check_body(&self.body)?;
        if let Some(h) = &self.body_html {
            check_body(h)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MailMoveArgs {
    pub account: String,
    #[serde(default = "default_inbox")]
    pub folder: String,
    pub uids: Vec<u32>,
    pub destination: String,
}

impl MailMoveArgs {
    pub fn validate(&self) -> Result<(), ToolError> {
        check_mail_folder(&self.folder, "folder")?;
        check_mail_folder(&self.destination, "destination")?;
        check_uids(&self.uids)?;
        if self.folder == self.destination {
            return Err(ToolError::invalid("destination is the same as the source folder"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MailFlagsArgs {
    pub account: String,
    #[serde(default = "default_inbox")]
    pub folder: String,
    pub uids: Vec<u32>,
    #[serde(default)]
    pub seen: Option<bool>,
    #[serde(default)]
    pub flagged: Option<bool>,
}

impl MailFlagsArgs {
    pub fn validate(&self) -> Result<(), ToolError> {
        check_mail_folder(&self.folder, "folder")?;
        check_uids(&self.uids)?;
        if self.seen.is_none() && self.flagged.is_none() {
            return Err(ToolError::invalid("give at least one of 'seen' or 'flagged'"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MailDeleteArgs {
    pub account: String,
    #[serde(default = "default_inbox")]
    pub folder: String,
    pub uids: Vec<u32>,
}

impl MailDeleteArgs {
    pub fn validate(&self) -> Result<(), ToolError> {
        check_mail_folder(&self.folder, "folder")?;
        check_uids(&self.uids)
    }
}

// ---------------------------------------------------------------------------------------------
// Files
// ---------------------------------------------------------------------------------------------

/// Normalizes a relative path; `allow_root` = whether `""` is acceptable.
pub fn rel_path(input: &str, allow_root: bool) -> Result<String, ToolError> {
    let p = normalize_rel_path(input).map_err(ToolError::Backend)?;
    if p.is_empty() && !allow_root {
        return Err(ToolError::invalid("this operation needs a path inside the folder, not the root"));
    }
    Ok(p)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilesListArgs {
    pub folder: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub offset: Option<u32>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilesReadArgs {
    pub folder: String,
    pub path: String,
    #[serde(default)]
    pub max_bytes: Option<u64>,
    #[serde(default)]
    pub offset: Option<u64>,
    #[serde(default)]
    pub allow_base64: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilesSearchArgs {
    pub folder: String,
    pub query: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub content: bool,
    #[serde(default)]
    pub max_results: Option<u32>,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ContentEncodingArg {
    #[default]
    Utf8,
    Base64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilesWriteArgs {
    pub folder: String,
    pub path: String,
    pub content: String,
    #[serde(default)]
    pub encoding: ContentEncodingArg,
    #[serde(default)]
    pub overwrite: bool,
    #[serde(default = "default_true")]
    pub create_parents: bool,
}

impl FilesWriteArgs {
    /// Normalized path and decoded bytes.
    pub fn decode(&self) -> Result<(String, Vec<u8>), ToolError> {
        let path = rel_path(&self.path, false)?;
        let data = match self.encoding {
            ContentEncodingArg::Utf8 => self.content.as_bytes().to_vec(),
            ContentEncodingArg::Base64 => flusso_core::util::b64_decode(self.content.trim())
                .map_err(|_| ToolError::invalid("content is not valid base64"))?,
        };
        if data.len() > MAX_WRITE_BYTES {
            return Err(ToolError::invalid(format!(
                "content is too large ({} bytes, max {MAX_WRITE_BYTES})",
                data.len()
            )));
        }
        Ok((path, data))
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilesMkdirArgs {
    pub folder: String,
    pub path: String,
    #[serde(default = "default_true")]
    pub parents: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilesMoveArgs {
    pub folder: String,
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub overwrite: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilesDeleteArgs {
    pub folder: String,
    pub path: String,
    #[serde(default)]
    pub recursive: bool,
}

// ---------------------------------------------------------------------------------------------
// System
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TelegramReadArgs {
    pub chat: String,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub before: Option<String>,
    #[serde(default)]
    pub since: Option<flusso_core::Timestamp>,
}

impl TelegramReadArgs {
    pub fn validate(&self) -> Result<(), ToolError> {
        if self.limit.is_some_and(|l| !(1..=100).contains(&l)) {
            return Err(ToolError::invalid("limit must be between 1 and 100"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TelegramSendArgs {
    pub chat: String,
    pub text: String,
    #[serde(default)]
    pub reply_to: Option<String>,
    #[serde(default)]
    pub silent: bool,
}

impl TelegramSendArgs {
    /// The text is sent as it is (no trimming: what the user approves is what arrives).
    pub fn validate(&self) -> Result<(), ToolError> {
        if self.text.trim().is_empty() {
            return Err(ToolError::invalid("text must not be empty"));
        }
        if flusso_core::telegram::tg_text_len(&self.text) > flusso_core::telegram::TG_MAX_TEXT_CHARS {
            return Err(ToolError::invalid(
                "text is too long: a Telegram message holds at most 4096 UTF-16 code units (an emoji counts as 2)",
            ));
        }
        if self.text.contains('\0') {
            return Err(ToolError::invalid("text contains a NUL character"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuidelinesArgs {
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionIdArgs {
    pub action_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CancelActionArgs {
    pub action_id: String,
    #[serde(default)]
    pub reason: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn address_forms() {
        let a: Vec<AddressArg> = serde_json::from_value(
            json!(["a@b.it", "Mario Rossi <mario@x.it>", {"name": "Anna", "email": "anna@y.it"}]),
        )
        .unwrap();
        let v = addresses(&a).unwrap();
        assert_eq!(v[0], MailAddress { name: None, email: "a@b.it".into() });
        assert_eq!(v[1], MailAddress { name: Some("Mario Rossi".into()), email: "mario@x.it".into() });
        assert_eq!(v[2].name.as_deref(), Some("Anna"));
        for bad in ["nope", "a b@c.it", "x@", "@x.it", "a@b.it\r\nBcc: evil@x.it"] {
            assert!(AddressArg::Text(bad.into()).to_address().is_err(), "{bad}");
        }
    }

    #[test]
    fn unknown_fields_and_validation() {
        assert!(parse::<MailDeleteArgs>(&json!({"account": "a", "uids": [1], "extra": 1})).is_err());
        let d: MailDeleteArgs = parse(&json!({"account": "a", "uids": [1]})).unwrap();
        assert_eq!(d.folder, "INBOX");
        let f: MailFlagsArgs = parse(&json!({"account": "a", "uids": [1]})).unwrap();
        assert!(f.validate().is_err());
        let w: FilesWriteArgs = parse(&json!({"folder": "f", "path": "../x", "content": ""})).unwrap();
        assert!(w.decode().is_err());
        let w: FilesWriteArgs =
            parse(&json!({"folder": "f", "path": "a/b.bin", "content": "AAEC", "encoding": "base64"})).unwrap();
        assert_eq!(w.decode().unwrap(), ("a/b.bin".into(), vec![0, 1, 2]));
        assert!(rel_path("", false).is_err());
        assert_eq!(rel_path("", true).unwrap(), "");
        let c: MailComposeArgs =
            parse(&json!({"account": "a", "subject": "x\ny", "body": "b", "to": ["a@b.it"]})).unwrap();
        assert!(c.validate(true).is_err(), "header injection in subject");
    }
}
