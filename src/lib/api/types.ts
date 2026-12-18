/**
 * FlussoMCP — frontend data contract.
 *
 * Mirrors the JSON of `crates/flusso-core/src/models.rs` (and a few DTOs of
 * `config.rs`) exactly: snake_case keys, enums as snake_case strings, timestamps as
 * RFC 3339 UTC strings (`2026-12-17T10:00:00.000Z`), `Option<T>` as `T | null`.
 *
 * Pure type declarations: no runtime code, no Tauri imports. Owned by the architect;
 * change it only together with the Rust models and docs/CONTRACTS.md.
 */

/** RFC 3339 UTC timestamp string. */
export type Timestamp = string;
/** Any JSON value. */
export type JsonValue = string | number | boolean | null | JsonValue[] | { [key: string]: JsonValue };

/** Error thrown (rejected) by every command. See `ErrorCode`. */
export interface ApiError {
  code: ErrorCode | (string & {});
  message: string;
}

/** Codes of `CoreError::code` and `BackendError::code`. */
export type ErrorCode =
  // core
  | "database"
  | "not_found"
  | "conflict"
  | "invalid_input"
  | "unauthorized"
  | "io"
  | "invalid_json"
  | "crypto"
  | "wrong_passphrase"
  | "master_key"
  | "unsupported_format"
  | "data_dir"
  // backends
  | "auth_failed"
  | "permission_denied"
  | "read_only"
  | "path_escapes_root"
  | "already_exists"
  | "timeout"
  | "network"
  | "too_large"
  | "unsupported"
  | "protocol"
  | "secret"
  | "other"
  // shell
  | "cancelled"
  | "internal";

export interface Page<T> {
  items: T[];
  /** Total rows matching the filter (ignores limit/offset). */
  total: number;
  limit: number;
  offset: number;
}

// ---------------------------------------------------------------------------------------------
// Fixed ids of seeded rows
// ---------------------------------------------------------------------------------------------

/** Builtin tag ids (stable across installs). */
export type BuiltinTagId =
  | "00000000-0000-7000-8000-000000000001" // email
  | "00000000-0000-7000-8000-000000000002" // file
  | "00000000-0000-7000-8000-000000000003" // sistema
  | "00000000-0000-7000-8000-000000000004"; // telegram

// ---------------------------------------------------------------------------------------------
// Tags
// ---------------------------------------------------------------------------------------------

export type TagTargetKind = "tool" | "mail_account" | "folder" | "guideline" | "telegram_chat";

export interface Tag {
  id: string;
  /** No spaces or commas (used in `?tags=a,b`). Max 40 chars. */
  name: string;
  /** CSS color, e.g. `#0B6E79`. */
  color: string;
  description: string | null;
  builtin: boolean;
}

export interface TagInput {
  name: string;
  color: string;
  description?: string | null;
}

export interface TagUsage {
  tools: number;
  mail_accounts: number;
  folders: number;
  guidelines: number;
  telegram_chats: number;
  total: number;
}

export type TagWithUsage = Tag & { usage: TagUsage };

// ---------------------------------------------------------------------------------------------
// Mail accounts
// ---------------------------------------------------------------------------------------------

export type MailSecurity = "tls" | "starttls" | "none";

export interface MailAccount {
  id: string;
  name: string;
  email: string;
  display_name: string | null;
  username: string;
  imap_host: string;
  imap_port: number;
  imap_security: MailSecurity;
  smtp_host: string;
  smtp_port: number;
  smtp_security: MailSecurity;
  /** Non-null when a password is stored in the vault. */
  secret_ref: string | null;
  signature: string | null;
  can_send: boolean;
  enabled: boolean;
  last_check_at: Timestamp | null;
  last_check_ok: boolean | null;
  last_check_error: string | null;
  created_at: Timestamp;
  updated_at: Timestamp;
  tag_ids: string[];
}

export interface MailAccountInput {
  name: string;
  email: string;
  display_name?: string | null;
  username: string;
  imap_host: string;
  imap_port: number;
  imap_security: MailSecurity;
  smtp_host: string;
  smtp_port: number;
  smtp_security: MailSecurity;
  signature?: string | null;
  can_send: boolean;
  enabled: boolean;
  /** When present, replaces the account tags. */
  tag_ids?: string[] | null;
}

// ---------------------------------------------------------------------------------------------
// Categories and folders
// ---------------------------------------------------------------------------------------------

export interface Category {
  id: string;
  name: string;
  /** lucide-react icon name (kebab-case), e.g. `folder`, `archive`. */
  icon: string;
  color: string;
  sort: number;
}

export interface CategoryInput {
  name: string;
  icon: string;
  color: string;
}

export type FolderProvider = "local" | "webdav" | "gdrive";
export type FolderAccess = "read" | "read_write";

export interface LocalConfig {
  /** Absolute path on this computer. */
  path: string;
}

export interface WebdavConfig {
  /** e.g. `https://cloud.example.com/remote.php/dav/files/mario` */
  base_url: string;
  username: string;
  /** `/` or a sub path such as `/Documenti`. */
  root_path: string;
}

export interface GdriveConfig {
  client_id: string;
  /** Drive folder id used as root; `root` = My Drive. */
  root_folder_id: string;
  account_email?: string | null;
}

/** Provider + its config, flattened into Folder / FolderInput. */
export type FolderConfig =
  | { provider: "local"; config: LocalConfig }
  | { provider: "webdav"; config: WebdavConfig }
  | { provider: "gdrive"; config: GdriveConfig };

export type Folder = {
  id: string;
  category_id: string;
  name: string;
  access: FolderAccess;
  enabled: boolean;
  /** Non-null when a credential is stored (WebDAV password, Google tokens). */
  secret_ref: string | null;
  created_at: Timestamp;
  updated_at: Timestamp;
  tag_ids: string[];
} & FolderConfig;

export type FolderInput = {
  category_id: string;
  name: string;
  access: FolderAccess;
  enabled: boolean;
  tag_ids?: string[] | null;
} & FolderConfig;

/** Credential passed when creating/updating/testing a remote folder. */
export type FolderCredential =
  | { type: "password"; password: string }
  /** Tokens obtained by `gdrive_oauth_complete` for this flow. */
  | { type: "gdrive_flow"; flow_id: string };

export interface GdriveOAuthStart {
  flow_id: string;
  /** Already opened in the system browser by the backend; shown as fallback link. */
  auth_url: string;
}

export interface GdriveOAuthResult {
  flow_id: string;
  account_email: string | null;
}

// ---------------------------------------------------------------------------------------------
// API keys
// ---------------------------------------------------------------------------------------------

export type Selector =
  | { mode: "all" }
  | { mode: "tags"; ids: string[] }
  | { mode: "only"; ids: string[] }
  | { mode: "none" };

export type KeyApproval = "inherit" | "always_ask" | "auto_approve";

/** Telegram permissions of a key. Reading and sending are separate: a key that may only
 *  propose messages cannot read the conversations. `chats.mode = "none"` = no Telegram tool. */
export interface TelegramScope {
  /** `only` ids are chat ids (`TelegramChat.id`). */
  chats: Selector;
  read: boolean;
  send: boolean;
}

export interface ApiKeyScopes {
  /** `only` ids are tool names. `none` is not meaningful for tools. */
  tools: Selector;
  mail_accounts: Selector;
  folders: Selector;
  /** false = read-only key. */
  allow_execute: boolean;
  approval: KeyApproval;
  /** Always present in what the backend returns. Keys created before the Telegram integration
   *  get `{ chats: { mode: "none" }, read: false, send: false }`; the backend applies the same
   *  default when an input omits the field. */
  telegram: TelegramScope;
}

export interface ApiKey {
  id: string;
  name: string;
  /** First 12 chars, e.g. `flusso_aB3dE`. */
  prefix: string;
  scopes: ApiKeyScopes;
  note: string | null;
  expires_at: Timestamp | null;
  last_used_at: Timestamp | null;
  revoked_at: Timestamp | null;
  created_at: Timestamp;
}

export interface ApiKeyInput {
  name: string;
  scopes: ApiKeyScopes;
  note?: string | null;
  expires_at?: Timestamp | null;
}

/** `plaintext` is shown once and never retrievable again. */
export interface CreatedApiKey {
  key: ApiKey;
  plaintext: string;
}

// ---------------------------------------------------------------------------------------------
// Tools and auto rules
// ---------------------------------------------------------------------------------------------

export type ToolKind = "read" | "execute";
export type ToolApproval = "ask" | "auto" | "block";

export interface ToolInfo {
  name: string;
  /** English title given to the AI. */
  title: string;
  /** English description given to the AI. */
  description: string;
  kind: ToolKind;
  /** `flusso_*` tools: always visible, cannot be disabled. */
  system: boolean;
  enabled: boolean;
  /** Meaningful only for `kind = "execute"`. */
  approval: ToolApproval;
  tag_ids: string[];
  input_schema: JsonValue;
}

export interface ToolSettingsPatch {
  enabled?: boolean | null;
  approval?: ToolApproval | null;
}

export type ResourceKind = "mail_account" | "folder" | "telegram_chat";

export interface AutoRule {
  id: string;
  tool: string;
  /** null = any key. */
  api_key_id: string | null;
  resource_kind: ResourceKind | null;
  resource_id: string | null;
  note: string | null;
  enabled: boolean;
  created_at: Timestamp;
  hits: number;
}

export interface AutoRuleInput {
  tool: string;
  api_key_id?: string | null;
  resource_kind?: ResourceKind | null;
  /** Requires `resource_kind`. */
  resource_id?: string | null;
  note?: string | null;
  enabled: boolean;
}

/** "Approva sempre azioni come questa". */
export interface RuleFromAction {
  same_key: boolean;
  same_resource: boolean;
  note?: string | null;
}

/** Result of `action_create_rule`: the new rule and the action as it ended up (it may have failed while running). */
export interface RuleFromActionResult {
  rule: AutoRule;
  action: Action;
}

// ---------------------------------------------------------------------------------------------
// Actions (queue)
// ---------------------------------------------------------------------------------------------

export type ActionStatus =
  | "pending"
  | "approved"
  | "executing"
  | "done"
  | "failed"
  | "rejected"
  | "expired"
  | "cancelled";

/** `user` | `auto` | `key` | `system` | `rule:<rule id>` | `telegram:<approver id>` (the name of
 *  the approver is in `Action.decided_by_name`). */
export type DecidedBy = "user" | "auto" | "key" | "system" | `rule:${string}` | `telegram:${string}`;

export interface MailAddress {
  name?: string | null;
  email: string;
}

export type EmailPreviewMode = "new" | "reply" | "reply_all" | "forward" | "draft";

export interface AttachmentPreview {
  filename: string;
  content_type: string | null;
  size: number | null;
}

export interface EmailPreview {
  type: "email";
  account_id: string;
  account_label: string;
  mode: EmailPreviewMode;
  from: MailAddress;
  to: MailAddress[];
  cc: MailAddress[];
  bcc: MailAddress[];
  /** Reply-To set on the message: replies go there, not to `from`. */
  reply_to: MailAddress[];
  subject: string;
  body_text: string;
  /** Exactly the HTML that is sent (sanitized, no remote resources); render in a sandboxed iframe. */
  body_html: string | null;
  attachments: AttachmentPreview[];
  original_subject: string | null;
}

export interface FilePreview {
  type: "file";
  folder_id: string;
  folder_label: string;
  path: string;
  operation: "create" | "overwrite";
  old_size: number | null;
  new_size: number;
  is_binary: boolean;
  /** Unified diff (old -> new); null for binaries. */
  diff: string | null;
  truncated: boolean;
  /** Overwrite only: modification time of the existing file when the preview was made. */
  old_modified?: Timestamp;
  /** Overwrite only: SHA-256 (hex) of the existing content, if it was read. */
  old_sha256?: string;
}

export interface PreviewField {
  label: string;
  value: string;
  /** Render monospace (paths, ids). */
  mono: boolean;
}

export interface OperationPreview {
  type: "operation";
  title: string;
  fields: PreviewField[];
  /** Affected items (email subjects, paths...). */
  items: string[];
  /** Delete-like: warning style. */
  destructive: boolean;
  /** Cannot be undone (e.g. emails already in the Trash): strong warning, explicit confirmation. */
  destructive_permanent: boolean;
}

/** An outgoing Telegram message: `text` is exactly what is sent (plain text, no formatting). */
export interface TelegramPreview {
  type: "telegram";
  chat_id: string;
  /** The name the user allowed (frozen then: see `TelegramChat.title`). */
  chat_title: string;
  chat_kind: TelegramChatKind;
  /** The chat's @username when the action was queued (without `@`), if it has one. */
  chat_username: string | null;
  /** Telegram's stable id of the chat: tells apart two chats with the same name. */
  chat_tg_id: number;
  text: string;
  /** The message being replied to, if any. */
  reply_to: { sender: string | null; excerpt: string } | null;
  /** Sent without a notification sound. */
  silent: boolean;
}

export type ActionPreview = EmailPreview | FilePreview | OperationPreview | TelegramPreview;

export interface Action {
  id: string;
  created_at: Timestamp;
  api_key_id: string | null;
  api_key_name: string | null;
  tool: string;
  args: JsonValue;
  /** Set when the user edited the arguments before approving. */
  original_args: JsonValue | null;
  summary: string;
  preview: ActionPreview | null;
  resource_kind: ResourceKind | null;
  resource_id: string | null;
  resource_label: string | null;
  status: ActionStatus;
  decided_at: Timestamp | null;
  decided_by: DecidedBy | null;
  /** Name of the approver when the decision came from Telegram (snapshot). */
  decided_by_name: string | null;
  decision_note: string | null;
  result: JsonValue | null;
  error: string | null;
  executed_at: Timestamp | null;
  expires_at: Timestamp | null;
}

export interface ActionFilter {
  /** Any of these (empty = all). */
  statuses?: ActionStatus[];
  tool?: string | null;
  api_key_id?: string | null;
  /** Actions whose tool carries this tag. */
  tag_id?: string | null;
  search?: string | null;
  /** Default 50, max 500. */
  limit?: number | null;
  offset?: number | null;
  /** true = oldest first (queue order). Default newest first. */
  oldest_first?: boolean;
}

export interface ActionCounts {
  pending: number;
  approved: number;
  executing: number;
  done: number;
  failed: number;
  rejected: number;
  expired: number;
  cancelled: number;
}

export interface BulkFailure {
  id: string;
  error: string;
}

export interface BulkResult {
  succeeded: string[];
  failed: BulkFailure[];
}

/** Summary/preview regenerated for edited arguments (while editing). */
export interface ActionDraftPreview {
  summary: string;
  preview: ActionPreview | null;
}

// ---------------------------------------------------------------------------------------------
// Activity
// ---------------------------------------------------------------------------------------------

export type ActivityKind = "read" | "execute" | "auth" | "system";

export interface ActivityEntry {
  id: string;
  ts: Timestamp;
  api_key_id: string | null;
  api_key_name: string | null;
  kind: ActivityKind;
  tool: string | null;
  summary: string;
  ok: boolean;
  error: string | null;
  duration_ms: number | null;
  action_id: string | null;
  /** Where the row comes from when it is not the app or the MCP server. */
  origin: ActivityOrigin | null;
  /** Name of the Telegram approver who caused it. */
  actor: string | null;
}

export type ActivityOrigin = "telegram";

export interface ActivityFilter {
  kinds?: ActivityKind[];
  /** Only rows with this origin. */
  origin?: ActivityOrigin | null;
  tool?: string | null;
  api_key_id?: string | null;
  ok?: boolean | null;
  /** Only the entries of this queue action. */
  action_id?: string | null;
  search?: string | null;
  since?: Timestamp | null;
  until?: Timestamp | null;
  /** Default 50, max 500. */
  limit?: number | null;
  offset?: number | null;
}

// ---------------------------------------------------------------------------------------------
// Guidelines
// ---------------------------------------------------------------------------------------------

export type GuidelineScope = "global" | "tags";

export interface Guideline {
  id: string;
  title: string;
  /** Markdown given to the AI. */
  body: string;
  scope: GuidelineScope;
  enabled: boolean;
  sort: number;
  created_at: Timestamp;
  updated_at: Timestamp;
  /** Meaningful when `scope = "tags"`. */
  tag_ids: string[];
}

export interface GuidelineInput {
  title: string;
  body: string;
  scope: GuidelineScope;
  enabled: boolean;
  /** Required (non-empty) when `scope = "tags"`. */
  tag_ids?: string[];
}

export interface ToolGuidelines {
  tool: string;
  text: string;
}

export interface GuidelinesPreview {
  /** Text of `initialize.result.instructions`. */
  instructions: string;
  guidelines: Guideline[];
  /** `Guidelines:` section appended to each tool description. */
  tools: ToolGuidelines[];
}

// ---------------------------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------------------------

/** null = off, `"forever"`, or an RFC 3339 instant. */
export type AutoAllUntil = null | "forever" | Timestamp;
export type AutoApproveDuration = "off" | "15m" | "1h" | "forever";
export type Theme = "system" | "light" | "dark";
export type Language = "it" | "en";

export interface Settings {
  server: { port: number; bind_lan: boolean; paused: boolean };
  approval: { wait_seconds: number; expire_hours: number; auto_all_until: AutoAllUntil };
  ui: { theme: Theme; language: Language };
  backup: { auto: boolean; keep: number };
  app: { close_to_tray: boolean };
  notifications: { enabled: boolean };
  /** In-app updates: automatic check, and the release the user chose to skip. */
  updates: { auto_check: boolean; skipped_version: string | null };
  /** Telegram bot preferences (the token is never here: it lives in the vault). `enabled` has
   *  no effect without a token; `retention_days` 1–365. */
  telegram: { enabled: boolean; detail: TelegramDetail; notify_updates: boolean; retention_days: number };
}

/** Partial update (runtime switches have dedicated commands). Ranges: port 1024–65535,
 *  wait_seconds 0–45, expire_hours 1–720, backup_keep 1–365. */
export interface SettingsPatch {
  server_port?: number | null;
  server_bind_lan?: boolean | null;
  approval_wait_seconds?: number | null;
  approval_expire_hours?: number | null;
  ui_theme?: Theme | null;
  ui_language?: Language | null;
  backup_auto?: boolean | null;
  backup_keep?: number | null;
  app_close_to_tray?: boolean | null;
  notifications_enabled?: boolean | null;
  updates_auto_check?: boolean | null;
  telegram_enabled?: boolean | null;
  telegram_detail?: TelegramDetail | null;
  telegram_notify_updates?: boolean | null;
  /** 1–365. */
  telegram_retention_days?: number | null;
}

// ---------------------------------------------------------------------------------------------
// Telegram (DESIGN.md section 11)
// ---------------------------------------------------------------------------------------------

/** State of the connection to the bot, tagged by `state`. */
export type TelegramConnection =
  | { state: "not_configured" }
  | { state: "disabled" }
  | { state: "connecting" }
  | { state: "online"; since: Timestamp }
  | { state: "offline"; error: string; retry_at: Timestamp | null }
  | { state: "unauthorized" }
  | { state: "conflict"; reason: "other_consumer" | "webhook" }
  | { state: "stopped" };

export interface TelegramBot {
  id: number;
  username: string;
  name: string;
  /** `false` = privacy mode on: in groups the bot only sees commands and replies to it. */
  can_read_group_messages: boolean | null;
}

/** A one-time code to link an approver. */
export interface TelegramLink {
  code: string;
  /** `https://t.me/<bot>?start=<code>` */
  url: string;
  expires_at: Timestamp;
  /** Wrong codes received so far: the bot never answers them, the page shows them. */
  wrong_attempts: number;
}

export interface TelegramStatus {
  connection: TelegramConnection;
  bot: TelegramBot | null;
  approvers: number;
  chats_allowed: number;
  chats_pending: number;
  /** The link code being waited for, if any. */
  link: TelegramLink | null;
  /** Why the last link code ended without linking anybody. `interrupted`: another program used
   *  the bot or the token was refused while the code was waiting (it could have been read). */
  link_failure: "expired" | "too_many_attempts" | "interrupted" | null;
  /** After an import or a backup restore: review approvers and chats, then switch the bot on. */
  needs_review: boolean;
}

export interface TelegramApprover {
  id: string;
  tg_user_id: number;
  name: string;
  username: string | null;
  linked_at: Timestamp;
  last_seen_at: Timestamp | null;
}

export type TelegramChatKind = "private" | "group" | "supergroup" | "channel";
export type TelegramChatAccess = "pending" | "allowed" | "blocked";

export interface TelegramChat {
  id: string;
  tg_chat_id: number;
  kind: TelegramChatKind;
  /** While the chat is `allowed` this is the name it had when the user allowed it: the other
   *  side can rename itself, the permission stays tied to the name the user saw. */
  title: string;
  /** The name on Telegram now, only when it differs from `title` (the chat was renamed). */
  live_title: string | null;
  username: string | null;
  access: TelegramChatAccess;
  /** The private chat of an approver (its control messages are never stored). */
  is_approver: boolean;
  /** `false` once the bot was removed from the group or blocked by the user. */
  bot_present: boolean;
  first_seen_at: Timestamp;
  last_message_at: Timestamp | null;
  message_count: number;
  tag_ids: string[];
}

/** A stored message of an allowed chat: what the AI can read. */
export interface TelegramMessage {
  id: string;
  chat_id: string;
  direction: "in" | "out";
  /** `media`: photo, file and the like; only the caption is kept. */
  kind: "text" | "media";
  sender_name: string | null;
  sender_username: string | null;
  sender_is_bot: boolean;
  text: string;
  date: Timestamp;
  /** Id of the stored message this one replies to. */
  reply_to_id: string | null;
  /** The queue action that sent it (outgoing messages). */
  action_id: string | null;
}

/** How much of an action the approval messages on Telegram show. `minimal` has no Approve button. */
export type TelegramDetail = "minimal" | "summary" | "preview";

// ---------------------------------------------------------------------------------------------
// Server, connection tests, app info
// ---------------------------------------------------------------------------------------------

export type ServerState = "starting" | "running" | "stopped" | "error";

export interface ServerStatus {
  state: ServerState;
  paused: boolean;
  host: string;
  port: number;
  /** e.g. `http://127.0.0.1:7411/mcp` */
  url: string;
  error: string | null;
  started_at: Timestamp | null;
}

export interface ServerInfo {
  status: ServerStatus;
  mcp_url: string;
  health_url: string;
  /** Present when LAN binding is on. */
  lan_urls: string[];
  /** Absolute path of the bundled `flusso-bridge` executable, if any. */
  bridge_path: string | null;
}

export interface ConnectionTestResult {
  /** For the Telegram bot: `false` also when the bot answers but a test message did not reach
   *  an approver (`error_code = "not_delivered"`). */
  ok: boolean;
  message: string;
  latency_ms: number | null;
  details: string[];
  error_code: string | null;
}

export type MasterKeySource = "keychain" | "file" | "provided";

export interface AppInfo {
  name: string;
  version: string;
  data_dir: string;
  db_path: string;
  backups_dir: string;
  vault: MasterKeySource;
  os: string;
  arch: string;
  /** Backup scheduled for restore at next start. */
  pending_restore: string | null;
}

// ---------------------------------------------------------------------------------------------
// In-app updates
// ---------------------------------------------------------------------------------------------

/** Updater state (`update_status`, event `update-status`). Nothing is installed without
 *  `update_install`, which the user starts from the update dialog. */
export type UpdateStatus =
  /** Nothing checked yet in this run, or the announced release was skipped. */
  | { state: "idle" }
  | { state: "checking" }
  | {
      state: "available";
      version: string;
      current_version: string;
      /** Release notes, plain text / light markdown (never rendered as HTML). */
      notes: string | null;
      pub_date: Timestamp | null;
    }
  /** `total` null when the server does not send the size. */
  | { state: "downloading"; version: string; downloaded: number; total: number | null }
  /** Downloaded and signature verified; the installer is about to run. */
  | { state: "ready"; version: string }
  /** The installer runs; the app closes and reopens. */
  | { state: "installing"; version: string }
  | { state: "up_to_date"; checked_at: Timestamp; current_version: string }
  /** `version` set = installing that release failed (retry installs); null = the check failed. */
  | { state: "error"; message: string; version: string | null }
  /** A newer release exists but this build cannot update in place (Linux deb/rpm, dev build). */
  | {
      state: "unsupported";
      reason: string;
      release_url: string;
      version: string;
      current_version: string;
      notes: string | null;
      pub_date: Timestamp | null;
    };

export type UpdateState = UpdateStatus["state"];

// ---------------------------------------------------------------------------------------------
// Export / import / backup
// ---------------------------------------------------------------------------------------------

export type ImportMode = "merge" | "replace";

export interface ImportCounts {
  tags: number;
  taggings: number;
  mail_accounts: number;
  categories: number;
  folders: number;
  api_keys: number;
  tool_settings: number;
  auto_rules: number;
  telegram_chats: number;
  guidelines: number;
  secrets: number;
}

export type ConflictResolution = "update_existing" | "merge_by_name";

export interface ImportConflict {
  kind: "tag" | "category" | "mail_account" | "folder" | "api_key" | "auto_rule" | "guideline";
  id: string;
  name: string;
  resolution: ConflictResolution;
}

export interface ImportPreview {
  format_version: number;
  app_version: string;
  exported_at: Timestamp;
  counts: ImportCounts;
  /** Relevant to `merge`. */
  conflicts: ImportConflict[];
  /** The file carries encrypted secrets (passphrase needed to import them). */
  has_secrets: boolean;
  warnings: string[];
}

/** Result of `config_import_pick`: the chosen file and its preview. */
export interface ImportSelection {
  path: string;
  preview: ImportPreview;
}

export interface ImportReport {
  mode: ImportMode;
  counts: ImportCounts;
  warnings: string[];
}

export interface BackupInfo {
  file_name: string;
  size_bytes: number;
  created_at: Timestamp;
  /** `pre-restore-*.db` copy taken automatically before a restore (never rotated). */
  safety_copy: boolean;
}

export interface RestoreScheduled {
  file_name: string;
  /** Always true: the restore happens at next start. */
  restart_required: boolean;
}

/** A file written through a native save dialog. */
export interface SavedFile {
  path: string;
  /** Rows / items written, when meaningful (CSV rows). */
  count: number | null;
}
