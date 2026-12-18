//! Data model (DESIGN.md section 4) plus the DTOs shared with the UI.
//!
//! JSON is snake_case everywhere; `src/lib/api/types.ts` mirrors these types exactly.
//! Timestamps are [`Timestamp`] (RFC 3339 UTC strings in JSON).

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::util::{Timestamp, str_enum};

// ---------------------------------------------------------------------------------------------
// Fixed ids of seeded rows (stable across installs so exports from one machine merge cleanly).
// ---------------------------------------------------------------------------------------------

/// Builtin tag `email`.
pub const TAG_EMAIL_ID: &str = "00000000-0000-7000-8000-000000000001";
/// Builtin tag `file`.
pub const TAG_FILE_ID: &str = "00000000-0000-7000-8000-000000000002";
/// Builtin tag `sistema`.
pub const TAG_SYSTEM_ID: &str = "00000000-0000-7000-8000-000000000003";
/// Builtin tag `telegram`.
pub const TAG_TELEGRAM_ID: &str = "00000000-0000-7000-8000-000000000004";
/// Default category "Documenti".
pub const CATEGORY_DOCUMENTS_ID: &str = "00000000-0000-7000-8000-000000000101";
/// Default category "Progetti".
pub const CATEGORY_PROJECTS_ID: &str = "00000000-0000-7000-8000-000000000102";
/// Default category "Archivio".
pub const CATEGORY_ARCHIVE_ID: &str = "00000000-0000-7000-8000-000000000103";

/// Secret reference convention for a mail account password.
pub fn mail_secret_ref(account_id: &str) -> String {
    format!("mail:{account_id}")
}

/// Secret reference convention for a folder credential (WebDAV password, Google tokens JSON).
pub fn folder_secret_ref(folder_id: &str) -> String {
    format!("folder:{folder_id}")
}

/// Vault reference of the Telegram bot token (there is one bot per installation).
pub const TELEGRAM_SECRET_REF: &str = "telegram:bot";

/// Generic paginated result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    /// Total rows matching the filter (ignoring limit/offset).
    pub total: u64,
    pub limit: u32,
    pub offset: u32,
}

// ---------------------------------------------------------------------------------------------
// Tags
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TagTargetKind {
    /// `target_id` is the tool name.
    Tool,
    MailAccount,
    Folder,
    Guideline,
    /// `target_id` is the internal chat id (`telegram_chats.id`).
    TelegramChat,
}
str_enum!(TagTargetKind {
    Tool => "tool", MailAccount => "mail_account", Folder => "folder", Guideline => "guideline",
    TelegramChat => "telegram_chat",
});

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tag {
    pub id: String,
    pub name: String,
    /// CSS color, e.g. `#0B6E79`.
    pub color: String,
    pub description: Option<String>,
    pub builtin: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagInput {
    pub name: String,
    pub color: String,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagUsage {
    pub tools: u32,
    pub mail_accounts: u32,
    pub folders: u32,
    pub guidelines: u32,
    #[serde(default)]
    pub telegram_chats: u32,
    pub total: u32,
}

/// A tag with its usage counts (Tags screen).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagWithUsage {
    #[serde(flatten)]
    pub tag: Tag,
    pub usage: TagUsage,
}

/// One row of `taggings`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Tagging {
    pub tag_id: String,
    pub target_kind: TagTargetKind,
    pub target_id: String,
}

// ---------------------------------------------------------------------------------------------
// Mail accounts
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MailSecurity {
    Tls,
    Starttls,
    None,
}
str_enum!(MailSecurity { Tls => "tls", Starttls => "starttls", None => "none" });

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailAccount {
    pub id: String,
    /// Label shown in the UI and to the AI (e.g. "Lavoro").
    pub name: String,
    pub email: String,
    pub display_name: Option<String>,
    pub username: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub imap_security: MailSecurity,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_security: MailSecurity,
    /// Reference into the vault (`mail:<id>`), `None` if no password stored.
    pub secret_ref: Option<String>,
    pub signature: Option<String>,
    pub can_send: bool,
    pub enabled: bool,
    pub last_check_at: Option<Timestamp>,
    pub last_check_ok: Option<bool>,
    pub last_check_error: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    /// Tag ids (from `taggings`, kind `mail_account`).
    pub tag_ids: Vec<String>,
}

/// Create / full update of a mail account. The password is passed separately to the
/// command and stored through the vault.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailAccountInput {
    pub name: String,
    pub email: String,
    #[serde(default)]
    pub display_name: Option<String>,
    pub username: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub imap_security: MailSecurity,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_security: MailSecurity,
    #[serde(default)]
    pub signature: Option<String>,
    pub can_send: bool,
    pub enabled: bool,
    /// When present, replaces the account tags in the same transaction.
    #[serde(default)]
    pub tag_ids: Option<Vec<String>>,
}

// ---------------------------------------------------------------------------------------------
// Categories and folders
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    pub id: String,
    pub name: String,
    /// lucide-react icon name, e.g. `folder`, `archive`.
    pub icon: String,
    pub color: String,
    pub sort: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CategoryInput {
    pub name: String,
    pub icon: String,
    pub color: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FolderProvider {
    Local,
    Webdav,
    Gdrive,
}
str_enum!(FolderProvider { Local => "local", Webdav => "webdav", Gdrive => "gdrive" });

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FolderAccess {
    Read,
    ReadWrite,
}
str_enum!(FolderAccess { Read => "read", ReadWrite => "read_write" });

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalConfig {
    /// Absolute path of the root directory on this machine.
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebdavConfig {
    /// e.g. `https://cloud.example.com/remote.php/dav/files/mario`
    pub base_url: String,
    pub username: String,
    /// Root inside the WebDAV space, `/` or e.g. `/Documenti`.
    pub root_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GdriveConfig {
    pub client_id: String,
    /// Drive folder id used as root (`root` = My Drive).
    pub root_folder_id: String,
    #[serde(default)]
    pub account_email: Option<String>,
}

/// Provider-specific configuration. In JSON it is flattened into the folder as
/// `"provider": "local", "config": { "path": "..." }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "provider", content = "config", rename_all = "snake_case")]
pub enum FolderConfig {
    Local(LocalConfig),
    Webdav(WebdavConfig),
    Gdrive(GdriveConfig),
}

impl FolderConfig {
    pub fn provider(&self) -> FolderProvider {
        match self {
            Self::Local(_) => FolderProvider::Local,
            Self::Webdav(_) => FolderProvider::Webdav,
            Self::Gdrive(_) => FolderProvider::Gdrive,
        }
    }

    /// The inner config as JSON (the `folders.config` column).
    pub fn config_json(&self) -> Value {
        match self {
            Self::Local(c) => serde_json::to_value(c),
            Self::Webdav(c) => serde_json::to_value(c),
            Self::Gdrive(c) => serde_json::to_value(c),
        }
        .unwrap_or(Value::Null)
    }

    /// Rebuilds from the `provider` and `config` columns.
    pub fn from_parts(provider: FolderProvider, config: Value) -> serde_json::Result<Self> {
        Ok(match provider {
            FolderProvider::Local => Self::Local(serde_json::from_value(config)?),
            FolderProvider::Webdav => Self::Webdav(serde_json::from_value(config)?),
            FolderProvider::Gdrive => Self::Gdrive(serde_json::from_value(config)?),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    pub id: String,
    pub category_id: String,
    pub name: String,
    #[serde(flatten)]
    pub config: FolderConfig,
    pub access: FolderAccess,
    pub enabled: bool,
    /// Vault reference (`folder:<id>`), `None` for local folders.
    pub secret_ref: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub tag_ids: Vec<String>,
}

impl Folder {
    pub fn provider(&self) -> FolderProvider {
        self.config.provider()
    }
    pub fn is_writable(&self) -> bool {
        self.access == FolderAccess::ReadWrite
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderInput {
    pub category_id: String,
    pub name: String,
    #[serde(flatten)]
    pub config: FolderConfig,
    pub access: FolderAccess,
    pub enabled: bool,
    #[serde(default)]
    pub tag_ids: Option<Vec<String>>,
}

impl FolderInput {
    /// A transient folder (id `unsaved`) to test settings before saving them.
    pub fn to_unsaved_folder(&self) -> Folder {
        let ts = crate::util::now();
        Folder {
            id: "unsaved".into(),
            category_id: self.category_id.clone(),
            name: self.name.clone(),
            config: self.config.clone(),
            access: self.access,
            enabled: self.enabled,
            secret_ref: None,
            created_at: ts,
            updated_at: ts,
            tag_ids: self.tag_ids.clone().unwrap_or_default(),
        }
    }
}

impl MailAccountInput {
    /// A transient account (id `unsaved`) to test settings before saving them.
    pub fn to_unsaved_account(&self) -> MailAccount {
        let ts = crate::util::now();
        MailAccount {
            id: "unsaved".into(),
            name: self.name.clone(),
            email: self.email.clone(),
            display_name: self.display_name.clone(),
            username: self.username.clone(),
            imap_host: self.imap_host.clone(),
            imap_port: self.imap_port,
            imap_security: self.imap_security,
            smtp_host: self.smtp_host.clone(),
            smtp_port: self.smtp_port,
            smtp_security: self.smtp_security,
            secret_ref: None,
            signature: self.signature.clone(),
            can_send: self.can_send,
            enabled: self.enabled,
            last_check_at: None,
            last_check_ok: None,
            last_check_error: None,
            created_at: ts,
            updated_at: ts,
            tag_ids: self.tag_ids.clone().unwrap_or_default(),
        }
    }
}

/// Credential given with a folder create/update/test command.
/// JSON: `{"type":"password","password":"..."}` or `{"type":"gdrive_flow","flow_id":"..."}`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FolderCredential {
    /// WebDAV (Nextcloud) password or app password.
    Password { password: String },
    /// Tokens obtained by a completed Google OAuth flow (held by `flusso-files`).
    GdriveFlow { flow_id: String },
}

impl std::fmt::Debug for FolderCredential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Password { .. } => f.write_str("Password(<redacted>)"),
            Self::GdriveFlow { flow_id } => f.debug_struct("GdriveFlow").field("flow_id", flow_id).finish(),
        }
    }
}

/// Result of starting the Google OAuth loopback flow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GdriveOAuthStart {
    pub flow_id: String,
    /// Consent URL (already opened in the system browser).
    pub auth_url: String,
}

/// Result of a completed Google OAuth flow, as returned to the UI (no tokens).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GdriveOAuthResult {
    pub flow_id: String,
    pub account_email: Option<String>,
}

/// A file written through a native save dialog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedFile {
    pub path: String,
    /// Rows / items written, when meaningful.
    pub count: Option<u64>,
}

// ---------------------------------------------------------------------------------------------
// API keys
// ---------------------------------------------------------------------------------------------

/// Which resources a key can see. JSON: `{"mode":"all"}`, `{"mode":"tags","ids":[..]}`,
/// `{"mode":"only","ids":[..]}`, `{"mode":"none"}`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "mode", content = "ids", rename_all = "snake_case")]
pub enum Selector {
    #[default]
    All,
    /// Tag ids: matches items carrying at least one of them.
    Tags(Vec<String>),
    /// Explicit ids (tool names for `tools`).
    Only(Vec<String>),
    None,
}

impl Selector {
    /// Generic matcher: `id` is the item id (tool name for tools), `item_tags` its tag ids.
    pub fn matches(&self, id: &str, item_tags: &[String]) -> bool {
        match self {
            Self::All => true,
            Self::None => false,
            Self::Only(ids) => ids.iter().any(|x| x == id),
            Self::Tags(tags) => tags.iter().any(|t| item_tags.contains(t)),
        }
    }

    /// Tag ids referenced by this selector (used for remapping on import).
    pub fn tag_ids_mut(&mut self) -> Option<&mut Vec<String>> {
        match self {
            Self::Tags(ids) => Some(ids),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyApproval {
    /// Follow tool policy, rules and the global auto-approve switch.
    #[default]
    Inherit,
    /// Always ask the user, ignoring auto-approve, tool `auto` policy and rules.
    AlwaysAsk,
    /// Executive actions of this key are approved automatically (still recorded).
    AutoApprove,
}
str_enum!(KeyApproval { Inherit => "inherit", AlwaysAsk => "always_ask", AutoApprove => "auto_approve" });

/// Telegram permissions of a key. Reading and sending are granted separately: a key that may
/// only propose messages must not be able to read the conversations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramScope {
    /// Which allowed chats the key may use (`Selector::None` = no Telegram tool at all).
    pub chats: Selector,
    /// `telegram_read_messages`.
    pub read: bool,
    /// `telegram_send_message` (also needs `allow_execute`).
    pub send: bool,
}

impl Default for TelegramScope {
    /// No Telegram access: what every key stored before the Telegram integration gets.
    fn default() -> Self {
        Self { chats: Selector::None, read: false, send: false }
    }
}

impl TelegramScope {
    /// Whether the key may use the allowed chat `id` at all.
    pub fn sees_chat(&self, id: &str, tag_ids: &[String]) -> bool {
        (self.read || self.send) && self.chats.matches(id, tag_ids)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiKeyScopes {
    pub tools: Selector,
    /// `Selector::None` = no mail access.
    pub mail_accounts: Selector,
    pub folders: Selector,
    /// `false` = read only key.
    pub allow_execute: bool,
    pub approval: KeyApproval,
    /// Missing in keys created before the Telegram integration: no Telegram permission then.
    #[serde(default)]
    pub telegram: TelegramScope,
}

impl Default for ApiKeyScopes {
    /// Everything visible, read only.
    fn default() -> Self {
        Self {
            tools: Selector::All,
            mail_accounts: Selector::All,
            folders: Selector::All,
            allow_execute: false,
            approval: KeyApproval::Inherit,
            telegram: TelegramScope::default(),
        }
    }
}

/// An API key as shown to the UI (the hash never leaves the store, except in exports).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiKey {
    pub id: String,
    pub name: String,
    /// First 12 characters of the key (`flusso_xxxxx`), for recognition.
    pub prefix: String,
    pub scopes: ApiKeyScopes,
    pub note: Option<String>,
    pub expires_at: Option<Timestamp>,
    pub last_used_at: Option<Timestamp>,
    pub revoked_at: Option<Timestamp>,
    pub created_at: Timestamp,
}

impl ApiKey {
    /// Not revoked and not expired at `now`.
    pub fn is_active(&self, now: Timestamp) -> bool {
        self.revoked_at.is_none() && self.expires_at.is_none_or(|e| e > now)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiKeyInput {
    pub name: String,
    pub scopes: ApiKeyScopes,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub expires_at: Option<Timestamp>,
}

/// Returned once on creation: `plaintext` is never stored nor shown again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedApiKey {
    pub key: ApiKey,
    pub plaintext: String,
}

// ---------------------------------------------------------------------------------------------
// Tools
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    /// R: runs immediately, logged.
    Read,
    /// X: goes through the approval engine.
    Execute,
}
str_enum!(ToolKind { Read => "read", Execute => "execute" });

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolApproval {
    #[default]
    Ask,
    Auto,
    Block,
}
str_enum!(ToolApproval { Ask => "ask", Auto => "auto", Block => "block" });

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSettings {
    pub tool: String,
    pub enabled: bool,
    /// Meaningful only for executive tools.
    pub approval: ToolApproval,
}

impl ToolSettings {
    pub fn default_for(tool: &str) -> Self {
        Self { tool: tool.to_owned(), enabled: true, approval: ToolApproval::Ask }
    }
}

/// Partial update of a tool's settings (Tools screen).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSettingsPatch {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub approval: Option<ToolApproval>,
}

/// Registration of a catalog tool: on first sight it gets default settings and default tags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRegistration {
    pub name: String,
    pub default_tag_ids: Vec<String>,
}

/// A catalog entry as shown in the Tools screen (built by the engine).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolInfo {
    pub name: String,
    /// Short human title (English, as given to the AI).
    pub title: String,
    pub description: String,
    pub kind: ToolKind,
    /// System tools (`flusso_*`) are always visible to every key and cannot be disabled.
    pub system: bool,
    pub enabled: bool,
    pub approval: ToolApproval,
    pub tag_ids: Vec<String>,
    /// JSON Schema of the input.
    pub input_schema: Value,
}

// ---------------------------------------------------------------------------------------------
// Auto rules
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceKind {
    MailAccount,
    Folder,
    /// A Telegram chat (`telegram_chats.id`).
    TelegramChat,
}
str_enum!(ResourceKind { MailAccount => "mail_account", Folder => "folder", TelegramChat => "telegram_chat" });

/// "Always approve actions like this one". `None` fields are wildcards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoRule {
    pub id: String,
    pub tool: String,
    pub api_key_id: Option<String>,
    pub resource_kind: Option<ResourceKind>,
    pub resource_id: Option<String>,
    pub note: Option<String>,
    pub enabled: bool,
    pub created_at: Timestamp,
    pub hits: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoRuleInput {
    pub tool: String,
    #[serde(default)]
    pub api_key_id: Option<String>,
    #[serde(default)]
    pub resource_kind: Option<ResourceKind>,
    #[serde(default)]
    pub resource_id: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    pub enabled: bool,
}

/// How a rule is derived from a queued action ("Approva sempre azioni come questa").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleFromAction {
    /// Restrict the rule to the API key that requested the action.
    pub same_key: bool,
    /// Restrict the rule to the same mail account / folder.
    pub same_resource: bool,
    #[serde(default)]
    pub note: Option<String>,
}

/// Outcome of "approve and always allow": the new rule and the action as it ended up (it may
/// have failed while running; the rule is kept because the action was approved).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleFromActionResult {
    pub rule: AutoRule,
    pub action: Action,
}

// ---------------------------------------------------------------------------------------------
// Actions (approval queue)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionStatus {
    Pending,
    Approved,
    Executing,
    Done,
    Failed,
    Rejected,
    Expired,
    Cancelled,
}
str_enum!(ActionStatus {
    Pending => "pending", Approved => "approved", Executing => "executing", Done => "done",
    Failed => "failed", Rejected => "rejected", Expired => "expired", Cancelled => "cancelled",
});

impl ActionStatus {
    /// No further transition possible.
    pub fn is_final(&self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Rejected | Self::Expired | Self::Cancelled)
    }
}

/// Who decided. JSON / DB string: `user`, `auto`, `rule:<id>`, `key`, `system`,
/// `telegram:<approver id>`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DecidedBy {
    User,
    /// Global auto-approve switch or tool policy `auto`.
    Auto,
    Rule(String),
    /// Key with `KeyApproval::AutoApprove`.
    Key,
    /// Expiry, restart recovery, cancellation by the AI.
    System,
    /// An approver, from the Telegram bot (the approver id; the name is in `decided_by_name`).
    Telegram(String),
}

impl DecidedBy {
    pub fn to_db(&self) -> String {
        match self {
            Self::User => "user".into(),
            Self::Auto => "auto".into(),
            Self::Rule(id) => format!("rule:{id}"),
            Self::Key => "key".into(),
            Self::System => "system".into(),
            Self::Telegram(id) => format!("telegram:{id}"),
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "user" => Self::User,
            "auto" => Self::Auto,
            "key" => Self::Key,
            "system" => Self::System,
            _ => match s.strip_prefix("telegram:") {
                Some(id) => Self::Telegram(id.to_owned()),
                None => Self::Rule(s.strip_prefix("rule:")?.to_owned()),
            },
        })
    }
}

impl std::fmt::Display for DecidedBy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_db())
    }
}

impl Serialize for DecidedBy {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_db())
    }
}

impl<'de> Deserialize<'de> for DecidedBy {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::parse(&s).ok_or_else(|| serde::de::Error::custom(format!("invalid decided_by '{s}'")))
    }
}

/// Who takes a decision on a queued action, with the name to remember in the history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decider {
    pub by: DecidedBy,
    /// Snapshot of the approver's name (`None` for the user at the app and for automatic decisions).
    pub name: Option<String>,
}

impl Decider {
    /// The user, in the app.
    pub fn user() -> Self {
        Self { by: DecidedBy::User, name: None }
    }

    /// An approver, from Telegram.
    pub fn telegram(approver: &TelegramApprover) -> Self {
        Self { by: DecidedBy::Telegram(approver.id.clone()), name: Some(approver.name.clone()) }
    }

    /// Any other decider without a name (auto decisions, system).
    pub fn anonymous(by: DecidedBy) -> Self {
        Self { by, name: None }
    }

    /// Origin of the activity rows this decision writes.
    pub fn origin(&self) -> Option<ActivityOrigin> {
        matches!(self.by, DecidedBy::Telegram(_)).then_some(ActivityOrigin::Telegram)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailAddress {
    #[serde(default)]
    pub name: Option<String>,
    pub email: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmailPreviewMode {
    New,
    Reply,
    ReplyAll,
    Forward,
    Draft,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentPreview {
    pub filename: String,
    pub content_type: Option<String>,
    pub size: Option<u64>,
}

/// An outgoing email rendered as an email.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmailPreview {
    pub account_id: String,
    pub account_label: String,
    pub mode: EmailPreviewMode,
    pub from: MailAddress,
    pub to: Vec<MailAddress>,
    #[serde(default)]
    pub cc: Vec<MailAddress>,
    #[serde(default)]
    pub bcc: Vec<MailAddress>,
    /// `Reply-To` addresses set on the message (replies would go there, not to `from`).
    #[serde(default)]
    pub reply_to: Vec<MailAddress>,
    pub subject: String,
    pub body_text: String,
    /// HTML body, if any: exactly the HTML that is sent (already sanitized, no remote
    /// resources).
    #[serde(default)]
    pub body_html: Option<String>,
    #[serde(default)]
    pub attachments: Vec<AttachmentPreview>,
    /// Subject of the message being replied to / forwarded.
    #[serde(default)]
    pub original_subject: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilePreviewOp {
    Create,
    Overwrite,
}

/// A file write rendered as a diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilePreview {
    pub folder_id: String,
    pub folder_label: String,
    pub path: String,
    pub operation: FilePreviewOp,
    pub old_size: Option<u64>,
    pub new_size: u64,
    pub is_binary: bool,
    /// Unified diff (old -> new) for text files; `None` for binaries.
    #[serde(default)]
    pub diff: Option<String>,
    /// The diff was cut to keep the preview small.
    #[serde(default)]
    pub truncated: bool,
    /// Modification time of the existing file when the preview was made (overwrite only).
    /// Execution refuses to run if the file changed since (the approved diff would be stale).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_modified: Option<Timestamp>,
    /// SHA-256 (hex) of the existing content when the preview was made, if it was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewField {
    pub label: String,
    pub value: String,
    /// Render in monospace (paths, ids).
    #[serde(default)]
    pub mono: bool,
}

/// Any other operation (move, flags, delete, mkdir...) as a titled list of fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationPreview {
    pub title: String,
    pub fields: Vec<PreviewField>,
    /// Items affected (subjects of emails, paths...).
    #[serde(default)]
    pub items: Vec<String>,
    /// Delete-like operations get a warning style.
    #[serde(default)]
    pub destructive: bool,
    /// The operation cannot be undone (e.g. deleting emails that are already in the Trash):
    /// the UI styles it as strongly destructive and asks for an explicit confirmation.
    #[serde(default)]
    pub destructive_permanent: bool,
}

/// The message a `telegram_send_message` replies to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramReplyRef {
    pub sender: Option<String>,
    pub excerpt: String,
}

/// An outgoing Telegram message: `text` is exactly what is sent (plain text, no formatting).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramPreview {
    pub chat_id: String,
    /// The name the user gave the permission to (see `TelegramChat::title`).
    pub chat_title: String,
    pub chat_kind: TelegramChatKind,
    /// `@username` of the chat when the action was queued: unlike the title, the other side
    /// cannot pick one that is already taken.
    #[serde(default)]
    pub chat_username: Option<String>,
    /// Telegram id of the chat: the one identifier that never changes (0 in previews stored
    /// before it existed).
    #[serde(default)]
    pub chat_tg_id: i64,
    pub text: String,
    #[serde(default)]
    pub reply_to: Option<TelegramReplyRef>,
    #[serde(default)]
    pub silent: bool,
}

/// What the user sees in the queue detail. JSON: `{"type":"email", ...fields}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ActionPreview {
    Email(EmailPreview),
    File(FilePreview),
    Operation(OperationPreview),
    Telegram(TelegramPreview),
}

impl ActionPreview {
    /// The action cannot be undone: every surface asks for an explicit second confirmation.
    pub fn is_destructive_permanent(&self) -> bool {
        matches!(self, Self::Operation(op) if op.destructive_permanent)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Action {
    pub id: String,
    pub created_at: Timestamp,
    pub api_key_id: Option<String>,
    pub api_key_name: Option<String>,
    pub tool: String,
    pub args: Value,
    /// Set when the user edited the arguments before approving.
    pub original_args: Option<Value>,
    pub summary: String,
    pub preview: Option<ActionPreview>,
    pub resource_kind: Option<ResourceKind>,
    pub resource_id: Option<String>,
    pub resource_label: Option<String>,
    pub status: ActionStatus,
    pub decided_at: Option<Timestamp>,
    pub decided_by: Option<DecidedBy>,
    /// Name of the approver when the decision came from Telegram (snapshot).
    #[serde(default)]
    pub decided_by_name: Option<String>,
    pub decision_note: Option<String>,
    pub result: Option<Value>,
    pub error: Option<String>,
    pub executed_at: Option<Timestamp>,
    pub expires_at: Option<Timestamp>,
}

/// Insert payload for an action. With `decision` set the action is stored directly as
/// `approved` (auto decision), otherwise as `pending`.
#[derive(Debug, Clone, PartialEq)]
pub struct NewAction {
    pub api_key_id: Option<String>,
    pub api_key_name: Option<String>,
    pub tool: String,
    pub args: Value,
    pub summary: String,
    pub preview: Option<ActionPreview>,
    pub resource_kind: Option<ResourceKind>,
    pub resource_id: Option<String>,
    pub resource_label: Option<String>,
    pub expires_at: Option<Timestamp>,
    pub decision: Option<DecidedBy>,
}

/// Replacement of the arguments of a pending action (edit before approve).
#[derive(Debug, Clone, PartialEq)]
pub struct ActionArgsUpdate {
    pub args: Value,
    pub summary: String,
    pub preview: Option<ActionPreview>,
    pub resource_kind: Option<ResourceKind>,
    pub resource_id: Option<String>,
    pub resource_label: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionFilter {
    /// Any of these statuses (empty / missing = all).
    #[serde(default)]
    pub statuses: Vec<ActionStatus>,
    #[serde(default)]
    pub tool: Option<String>,
    #[serde(default)]
    pub api_key_id: Option<String>,
    /// Tag id: actions whose tool carries this tag.
    #[serde(default)]
    pub tag_id: Option<String>,
    /// Case-insensitive search in summary, tool and resource label.
    #[serde(default)]
    pub search: Option<String>,
    /// Default 50, max 500.
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub offset: Option<u32>,
    /// `true` = oldest first (queue order); default newest first.
    #[serde(default)]
    pub oldest_first: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionCounts {
    pub pending: u64,
    pub approved: u64,
    pub executing: u64,
    pub done: u64,
    pub failed: u64,
    pub rejected: u64,
    pub expired: u64,
    pub cancelled: u64,
}

/// Outcome of a bulk approve / reject.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkResult {
    pub succeeded: Vec<String>,
    pub failed: Vec<BulkFailure>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkFailure {
    pub id: String,
    pub error: String,
}

/// Regenerated summary/preview for edited arguments (shown while editing).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActionDraftPreview {
    pub summary: String,
    pub preview: Option<ActionPreview>,
}

// ---------------------------------------------------------------------------------------------
// Activity
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityKind {
    Read,
    Execute,
    Auth,
    System,
}
str_enum!(ActivityKind { Read => "read", Execute => "execute", Auth => "auth", System => "system" });

/// Where an activity row comes from when it is not the app or the MCP server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityOrigin {
    Telegram,
}
str_enum!(ActivityOrigin { Telegram => "telegram" });

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityEntry {
    pub id: String,
    pub ts: Timestamp,
    pub api_key_id: Option<String>,
    pub api_key_name: Option<String>,
    pub kind: ActivityKind,
    pub tool: Option<String>,
    pub summary: String,
    pub ok: bool,
    pub error: Option<String>,
    pub duration_ms: Option<u64>,
    pub action_id: Option<String>,
    /// `telegram` when the row was caused from the bot (`null` otherwise).
    #[serde(default)]
    pub origin: Option<ActivityOrigin>,
    /// Name of the approver who caused it.
    #[serde(default)]
    pub actor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewActivity {
    pub api_key_id: Option<String>,
    pub api_key_name: Option<String>,
    pub kind: ActivityKind,
    pub tool: Option<String>,
    pub summary: String,
    pub ok: bool,
    pub error: Option<String>,
    pub duration_ms: Option<u64>,
    pub action_id: Option<String>,
    pub origin: Option<ActivityOrigin>,
    pub actor: Option<String>,
}

impl NewActivity {
    /// A successful `system` row without key, tool or action.
    pub fn system(summary: impl Into<String>) -> Self {
        Self {
            api_key_id: None,
            api_key_name: None,
            kind: ActivityKind::System,
            tool: None,
            summary: summary.into(),
            ok: true,
            error: None,
            duration_ms: None,
            action_id: None,
            origin: None,
            actor: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityFilter {
    #[serde(default)]
    pub kinds: Vec<ActivityKind>,
    #[serde(default)]
    pub tool: Option<String>,
    #[serde(default)]
    pub api_key_id: Option<String>,
    #[serde(default)]
    pub ok: Option<bool>,
    /// Only the entries of this queue action.
    #[serde(default)]
    pub action_id: Option<String>,
    /// Only the entries caused from this origin.
    #[serde(default)]
    pub origin: Option<ActivityOrigin>,
    #[serde(default)]
    pub search: Option<String>,
    #[serde(default)]
    pub since: Option<Timestamp>,
    #[serde(default)]
    pub until: Option<Timestamp>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub offset: Option<u32>,
}

// ---------------------------------------------------------------------------------------------
// Guidelines
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuidelineScope {
    Global,
    Tags,
}
str_enum!(GuidelineScope { Global => "global", Tags => "tags" });

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Guideline {
    pub id: String,
    pub title: String,
    /// Markdown text given to the AI.
    pub body: String,
    pub scope: GuidelineScope,
    pub enabled: bool,
    pub sort: i64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    /// Tag ids (meaningful when `scope = tags`).
    pub tag_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuidelineInput {
    pub title: String,
    pub body: String,
    pub scope: GuidelineScope,
    pub enabled: bool,
    #[serde(default)]
    pub tag_ids: Vec<String>,
}

/// How guidelines reach the AI for a given key / tag set (Guidelines screen preview).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuidelinesPreview {
    /// Text of `initialize.result.instructions`.
    pub instructions: String,
    /// Guidelines included, in order.
    pub guidelines: Vec<Guideline>,
    /// Per-tool `Guidelines:` section appended to tool descriptions (only tools that get one).
    pub tools: Vec<ToolGuidelines>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolGuidelines {
    pub tool: String,
    pub text: String,
}

// ---------------------------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------------------------

/// `approval.auto_all_until`: JSON `null` (off), `"forever"` or an RFC 3339 instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AutoApprove {
    #[default]
    Off,
    Until(Timestamp),
    Forever,
}

impl AutoApprove {
    pub fn is_active(&self, now: Timestamp) -> bool {
        match self {
            Self::Off => false,
            Self::Forever => true,
            Self::Until(t) => *t > now,
        }
    }
}

impl Serialize for AutoApprove {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Off => s.serialize_none(),
            Self::Forever => s.serialize_str("forever"),
            Self::Until(t) => s.serialize_str(&crate::util::ts_to_sql(t)),
        }
    }
}

impl<'de> Deserialize<'de> for AutoApprove {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Option::<String>::deserialize(d)? {
            None => Ok(Self::Off),
            Some(s) if s == "forever" => Ok(Self::Forever),
            Some(s) => crate::util::ts_from_sql(&s).map(Self::Until).map_err(serde::de::Error::custom),
        }
    }
}

/// Choices of the auto-approve switch in the queue header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutoApproveDuration {
    #[serde(rename = "off")]
    Off,
    #[serde(rename = "15m")]
    Minutes15,
    #[serde(rename = "1h")]
    Hour1,
    #[serde(rename = "forever")]
    Forever,
}

impl AutoApproveDuration {
    pub fn resolve(self, now: Timestamp) -> AutoApprove {
        match self {
            Self::Off => AutoApprove::Off,
            Self::Minutes15 => AutoApprove::Until(now + chrono::Duration::minutes(15)),
            Self::Hour1 => AutoApprove::Until(now + chrono::Duration::hours(1)),
            Self::Forever => AutoApprove::Forever,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    It,
    En,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerSettings {
    pub port: u16,
    pub bind_lan: bool,
    pub paused: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalSettings {
    /// How long a tool call waits for the user's decision (0..=45, see `store::MAX_WAIT_SECONDS`).
    pub wait_seconds: u32,
    /// Pending actions expire after this many hours.
    pub expire_hours: u32,
    pub auto_all_until: AutoApprove,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiSettings {
    pub theme: Theme,
    pub language: Language,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupSettings {
    pub auto: bool,
    pub keep: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettings {
    pub close_to_tray: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationSettings {
    pub enabled: bool,
}

/// In-app updates from the GitHub releases (nothing is ever installed without the user).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateSettings {
    /// Check for a new release shortly after startup and then every few hours.
    pub auto_check: bool,
    /// Version the user chose to skip: the automatic check does not announce it again.
    pub skipped_version: Option<String>,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self { auto_check: true, skipped_version: None }
    }
}

/// How much of an action the approval messages sent to Telegram show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TelegramDetail {
    /// Only "an action is waiting": no Approve button (nothing is approved unseen).
    Minimal,
    /// Tool, key, the queue summary and tags.
    #[default]
    Summary,
    /// The summary plus an excerpt of the preview.
    Preview,
}
str_enum!(TelegramDetail { Minimal => "minimal", Summary => "summary", Preview => "preview" });

/// Preferences of the Telegram integration (the token lives only in the vault).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramSettings {
    /// Master switch of the bot (no effect without a token).
    pub enabled: bool,
    pub detail: TelegramDetail,
    /// Tell the approvers when a new version of the app is available.
    pub notify_updates: bool,
    /// Messages of allowed chats are kept this many days (1..=365).
    pub retention_days: u32,
}

impl Default for TelegramSettings {
    fn default() -> Self {
        Self { enabled: true, detail: TelegramDetail::Summary, notify_updates: false, retention_days: 30 }
    }
}

/// All settings, grouped like the `settings` keys (`server.port` -> `server.port`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub server: ServerSettings,
    pub approval: ApprovalSettings,
    pub ui: UiSettings,
    pub backup: BackupSettings,
    pub app: AppSettings,
    pub notifications: NotificationSettings,
    /// Missing in files exported by older versions: defaults then.
    #[serde(default)]
    pub updates: UpdateSettings,
    /// Missing in files exported by older versions: defaults then.
    #[serde(default)]
    pub telegram: TelegramSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            server: ServerSettings { port: 7411, bind_lan: false, paused: false },
            approval: ApprovalSettings { wait_seconds: 30, expire_hours: 24, auto_all_until: AutoApprove::Off },
            ui: UiSettings { theme: Theme::System, language: Language::It },
            backup: BackupSettings { auto: true, keep: 7 },
            app: AppSettings { close_to_tray: true },
            notifications: NotificationSettings { enabled: true },
            updates: UpdateSettings::default(),
            telegram: TelegramSettings::default(),
        }
    }
}

/// Partial update from the Settings screen. Runtime switches (`server.paused`,
/// `approval.auto_all_until`) have dedicated commands and are not part of the patch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsPatch {
    #[serde(default)]
    pub server_port: Option<u16>,
    #[serde(default)]
    pub server_bind_lan: Option<bool>,
    #[serde(default)]
    pub approval_wait_seconds: Option<u32>,
    #[serde(default)]
    pub approval_expire_hours: Option<u32>,
    #[serde(default)]
    pub ui_theme: Option<Theme>,
    #[serde(default)]
    pub ui_language: Option<Language>,
    #[serde(default)]
    pub backup_auto: Option<bool>,
    #[serde(default)]
    pub backup_keep: Option<u32>,
    #[serde(default)]
    pub app_close_to_tray: Option<bool>,
    #[serde(default)]
    pub notifications_enabled: Option<bool>,
    #[serde(default)]
    pub updates_auto_check: Option<bool>,
    #[serde(default)]
    pub telegram_enabled: Option<bool>,
    #[serde(default)]
    pub telegram_detail: Option<TelegramDetail>,
    #[serde(default)]
    pub telegram_notify_updates: Option<bool>,
    #[serde(default)]
    pub telegram_retention_days: Option<u32>,
}

impl SettingsPatch {
    /// Whether the patch changes a `telegram.*` preference.
    pub fn touches_telegram(&self) -> bool {
        self.telegram_enabled.is_some()
            || self.telegram_detail.is_some()
            || self.telegram_notify_updates.is_some()
            || self.telegram_retention_days.is_some()
    }
}

// ---------------------------------------------------------------------------------------------
// Telegram (DESIGN.md section 11)
// ---------------------------------------------------------------------------------------------

/// State of the connection to the bot. JSON is tagged by `state`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum TelegramConnection {
    /// No token in the vault.
    NotConfigured,
    /// Token present, `telegram.enabled = false`.
    Disabled,
    Connecting,
    Online {
        since: Timestamp,
    },
    /// Network problem: retried with backoff.
    Offline {
        error: String,
        retry_at: Option<Timestamp>,
    },
    /// Telegram refuses the token (revoked or wrong): polling is stopped.
    Unauthorized,
    Conflict {
        reason: TelegramConflictReason,
    },
    /// Stopped on purpose (quit, update install).
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TelegramConflictReason {
    /// Another program is polling the same bot.
    OtherConsumer,
    /// The bot has a webhook: it belongs to another service.
    Webhook,
}

/// Identity of the bot as returned by `getMe`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramBot {
    pub id: i64,
    pub username: String,
    pub name: String,
    /// `false` = privacy mode on: in groups the bot only sees commands and replies to it.
    #[serde(default)]
    pub can_read_group_messages: Option<bool>,
}

/// A one-time code to link an approver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramLink {
    pub code: String,
    /// `https://t.me/<bot>?start=<code>`.
    pub url: String,
    pub expires_at: Timestamp,
    /// Wrong codes the bot received while this one was waiting (the bot never answers them:
    /// this is how the page tells the user that a typed code did not match).
    #[serde(default)]
    pub wrong_attempts: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TelegramLinkFailure {
    Expired,
    TooManyAttempts,
    /// Cancelled because another program used the bot token (or Telegram refused it) while the
    /// code was waiting: whoever that was may have read the code.
    Interrupted,
}

/// Everything the Telegram page header needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramStatus {
    pub connection: TelegramConnection,
    pub bot: Option<TelegramBot>,
    pub approvers: u32,
    pub chats_allowed: u32,
    pub chats_pending: u32,
    /// The link code being waited for, if any.
    pub link: Option<TelegramLink>,
    /// Why the last link code ended without linking anybody.
    pub link_failure: Option<TelegramLinkFailure>,
    /// After an import or a backup restore: the user must review approvers and chats.
    pub needs_review: bool,
}

/// A Telegram user allowed to approve from the bot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramApprover {
    pub id: String,
    pub tg_user_id: i64,
    /// Private chat with the bot (equal to the user id). Not part of the UI contract.
    #[serde(default, skip_serializing)]
    pub tg_chat_id: i64,
    pub name: String,
    pub username: Option<String>,
    pub linked_at: Timestamp,
    pub last_seen_at: Option<Timestamp>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TelegramChatKind {
    Private,
    Group,
    Supergroup,
    Channel,
}
str_enum!(TelegramChatKind { Private => "private", Group => "group", Supergroup => "supergroup", Channel => "channel" });

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TelegramChatAccess {
    /// Known, not yet decided by the user: invisible to the AI.
    Pending,
    /// The AI tools may use it (within the key scopes).
    Allowed,
    /// Ignored and never proposed again.
    Blocked,
}
str_enum!(TelegramChatAccess { Pending => "pending", Allowed => "allowed", Blocked => "blocked" });

/// A chat the bot knows about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramChat {
    pub id: String,
    pub tg_chat_id: i64,
    pub kind: TelegramChatKind,
    /// The name used everywhere (queue, approval cards, AI tools). It follows Telegram while
    /// the chat is pending or blocked and is frozen when the user allows the chat: whoever is
    /// on the other side cannot change it afterwards.
    pub title: String,
    /// The name on Telegram now, when it differs from `title` (renamed since it was allowed).
    #[serde(default)]
    pub live_title: Option<String>,
    pub username: Option<String>,
    pub access: TelegramChatAccess,
    /// The private chat of an approver (control messages are never stored).
    pub is_approver: bool,
    /// `false` once the bot was removed from the group or blocked by the user.
    pub bot_present: bool,
    pub first_seen_at: Timestamp,
    pub last_message_at: Option<Timestamp>,
    pub message_count: u64,
    pub tag_ids: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TelegramDirection {
    In,
    Out,
}
str_enum!(TelegramDirection { In => "in", Out => "out" });

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TelegramMessageKind {
    Text,
    /// Photo, file and the like: only the caption is kept, the media is never downloaded.
    Media,
}
str_enum!(TelegramMessageKind { Text => "text", Media => "media" });

/// A stored message of an allowed chat (what the AI can read).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramMessage {
    pub id: String,
    pub chat_id: String,
    /// Telegram's message id inside the chat. Not part of the UI contract.
    #[serde(default, skip_serializing)]
    pub tg_message_id: i64,
    pub direction: TelegramDirection,
    pub kind: TelegramMessageKind,
    pub sender_name: Option<String>,
    pub sender_username: Option<String>,
    pub sender_is_bot: bool,
    pub text: String,
    pub date: Timestamp,
    /// Internal id of the message this one replies to, when it is stored too.
    pub reply_to_id: Option<String>,
    /// The queue action that sent it (outgoing messages).
    pub action_id: Option<String>,
}

// ---------------------------------------------------------------------------------------------
// Server, connection tests, app info (UI DTOs)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerState {
    Starting,
    Running,
    Stopped,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerStatus {
    pub state: ServerState,
    /// Paused = listening but refusing tool calls (DESIGN: Pausa).
    pub paused: bool,
    /// Bind address, e.g. `127.0.0.1`.
    pub host: String,
    pub port: u16,
    /// e.g. `http://127.0.0.1:7411/mcp`.
    pub url: String,
    pub error: Option<String>,
    pub started_at: Option<Timestamp>,
}

/// Data for the "Chiavi e connessione" screen snippets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerInfo {
    pub status: ServerStatus,
    /// Local MCP endpoint URL (`http://127.0.0.1:<port>/mcp`).
    pub mcp_url: String,
    pub health_url: String,
    /// LAN URLs when `bind_lan` is on.
    pub lan_urls: Vec<String>,
    /// Absolute path of the `flusso-bridge` executable if bundled.
    pub bridge_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionTestResult {
    pub ok: bool,
    /// Human readable outcome (localized by the backend when possible).
    pub message: String,
    pub latency_ms: Option<u64>,
    #[serde(default)]
    pub details: Vec<String>,
    /// Error code when `ok = false` (see `BackendError::code`).
    #[serde(default)]
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MasterKeySource {
    /// OS keychain (Windows Credential Manager, macOS Keychain, Secret Service).
    Keychain,
    /// `master.key` file in the data directory.
    File,
    /// Explicit key (tests).
    Provided,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppInfo {
    pub name: String,
    pub version: String,
    pub data_dir: String,
    pub db_path: String,
    pub backups_dir: String,
    pub vault: MasterKeySource,
    pub os: String,
    pub arch: String,
    /// Backup file name scheduled to be restored at next start.
    pub pending_restore: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn selector_json_shape() {
        assert_eq!(serde_json::to_value(Selector::All).unwrap(), json!({"mode":"all"}));
        assert_eq!(serde_json::to_value(Selector::None).unwrap(), json!({"mode":"none"}));
        assert_eq!(serde_json::to_value(Selector::Tags(vec!["a".into()])).unwrap(), json!({"mode":"tags","ids":["a"]}));
        let s: Selector = serde_json::from_value(json!({"mode":"only","ids":["x","y"]})).unwrap();
        assert_eq!(s, Selector::Only(vec!["x".into(), "y".into()]));
        let s: Selector = serde_json::from_value(json!({"mode":"all"})).unwrap();
        assert_eq!(s, Selector::All);
        assert!(Selector::Tags(vec!["t".into()]).matches("x", &["t".into()]));
        assert!(!Selector::None.matches("x", &[]));
    }

    #[test]
    fn scopes_json_shape() {
        let v = serde_json::to_value(ApiKeyScopes::default()).unwrap();
        assert_eq!(
            v,
            json!({"tools":{"mode":"all"},"mail_accounts":{"mode":"all"},"folders":{"mode":"all"},
                   "allow_execute":false,"approval":"inherit",
                   "telegram":{"chats":{"mode":"none"},"read":false,"send":false}})
        );
        // Keys stored before the Telegram integration have no `telegram` field: no permission.
        let old: ApiKeyScopes = serde_json::from_value(json!({"tools":{"mode":"all"},"mail_accounts":{"mode":"all"},
            "folders":{"mode":"all"},"allow_execute":true,"approval":"inherit"}))
        .unwrap();
        assert_eq!(old.telegram, TelegramScope::default());
        assert!(!old.telegram.sees_chat("c1", &[]));
        let all = TelegramScope { chats: Selector::All, read: false, send: false };
        assert!(!all.sees_chat("c1", &[]), "a selector alone grants nothing");
    }

    #[test]
    fn telegram_json_shapes() {
        assert_eq!(serde_json::to_value(DecidedBy::Telegram("a1".into())).unwrap(), json!("telegram:a1"));
        let d: DecidedBy = serde_json::from_value(json!("telegram:a1")).unwrap();
        assert_eq!(d, DecidedBy::Telegram("a1".into()));
        assert_eq!(serde_json::to_value(TelegramConnection::NotConfigured).unwrap(), json!({"state":"not_configured"}));
        assert_eq!(
            serde_json::to_value(TelegramConnection::Conflict { reason: TelegramConflictReason::OtherConsumer })
                .unwrap(),
            json!({"state":"conflict","reason":"other_consumer"})
        );
        let a = TelegramApprover {
            id: "a1".into(),
            tg_user_id: 7,
            tg_chat_id: 7,
            name: "Mario".into(),
            username: None,
            linked_at: crate::util::now(),
            last_seen_at: None,
        };
        let v = serde_json::to_value(&a).unwrap();
        assert!(v.get("tg_chat_id").is_none(), "the chat id is not part of the UI contract");
        assert_eq!(Decider::telegram(&a).origin(), Some(ActivityOrigin::Telegram));
        assert_eq!(Decider::user().origin(), None);
        let p = ActionPreview::Telegram(TelegramPreview {
            chat_id: "c".into(),
            chat_title: "Famiglia".into(),
            chat_kind: TelegramChatKind::Group,
            chat_username: None,
            chat_tg_id: -5,
            text: "ciao".into(),
            reply_to: None,
            silent: false,
        });
        assert_eq!(serde_json::to_value(&p).unwrap()["type"], "telegram");
        // settings exported before the integration
        let mut v = serde_json::to_value(Settings::default()).unwrap();
        v.as_object_mut().unwrap().remove("telegram");
        let old: Settings = serde_json::from_value(v).unwrap();
        assert_eq!(old.telegram, TelegramSettings::default());
        assert!(
            SettingsPatch { telegram_detail: Some(TelegramDetail::Minimal), ..Default::default() }.touches_telegram()
        );
    }

    #[test]
    fn folder_json_shape() {
        let f = FolderInput {
            category_id: "c".into(),
            name: "Docs".into(),
            config: FolderConfig::Local(LocalConfig { path: "/tmp/x".into() }),
            access: FolderAccess::ReadWrite,
            enabled: true,
            tag_ids: None,
        };
        let v = serde_json::to_value(&f).unwrap();
        assert_eq!(v["provider"], "local");
        assert_eq!(v["config"]["path"], "/tmp/x");
        assert_eq!(v["access"], "read_write");
        let back: FolderInput = serde_json::from_value(v).unwrap();
        assert_eq!(back, f);
    }

    #[test]
    fn decided_by_and_auto_approve_json() {
        assert_eq!(serde_json::to_value(DecidedBy::Rule("r1".into())).unwrap(), json!("rule:r1"));
        let d: DecidedBy = serde_json::from_value(json!("user")).unwrap();
        assert_eq!(d, DecidedBy::User);
        assert!(serde_json::from_value::<DecidedBy>(json!("bogus")).is_err());

        assert_eq!(serde_json::to_value(AutoApprove::Off).unwrap(), Value::Null);
        assert_eq!(serde_json::to_value(AutoApprove::Forever).unwrap(), json!("forever"));
        let t = crate::util::now();
        let a: AutoApprove = serde_json::from_value(serde_json::to_value(AutoApprove::Until(t)).unwrap()).unwrap();
        assert_eq!(a, AutoApprove::Until(t));
        assert_eq!(serde_json::to_value(AutoApproveDuration::Minutes15).unwrap(), json!("15m"));
    }

    #[test]
    fn preview_json_shape() {
        let p = ActionPreview::Operation(OperationPreview {
            title: "Sposta".into(),
            fields: vec![],
            items: vec![],
            destructive: false,
            destructive_permanent: false,
        });
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(v["type"], "operation");
        assert_eq!(v["title"], "Sposta");
    }

    #[test]
    fn credential_json_and_debug() {
        let c: FolderCredential = serde_json::from_value(json!({"type":"password","password":"s3cret"})).unwrap();
        assert!(!format!("{c:?}").contains("s3cret"), "Debug must not leak the password");
        let g = FolderCredential::GdriveFlow { flow_id: "f1".into() };
        assert_eq!(serde_json::to_value(&g).unwrap(), json!({"type":"gdrive_flow","flow_id":"f1"}));
        let unsaved = crate::store::test_inputs::folder_input("X").to_unsaved_folder();
        assert_eq!(unsaved.id, "unsaved");
    }
}
