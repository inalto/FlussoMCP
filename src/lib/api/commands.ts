/**
 * FlussoMCP — Tauri command and event contract.
 *
 * `Commands` maps every command name to its argument object and result. The Rust side
 * (src-tauri) declares each command with `#[tauri::command(rename_all = "snake_case")]`
 * so argument keys are snake_case exactly as written here; `null` results are `()` in Rust.
 * Failures reject with an `ApiError` (`{ code, message }`).
 *
 * Commands that need a native dialog (pick a directory, save/open a file) show it in the
 * backend and resolve to `null` when the user cancels.
 *
 * Pure type declarations: no runtime code, no Tauri imports. Owned by the architect;
 * change it only together with docs/CONTRACTS.md.
 */

import type {
  Action,
  ActionCounts,
  ActionDraftPreview,
  ActionFilter,
  ActivityEntry,
  ActivityFilter,
  ApiKey,
  ApiKeyInput,
  AppInfo,
  AutoApproveDuration,
  AutoRule,
  AutoRuleInput,
  BackupInfo,
  BulkResult,
  Category,
  CategoryInput,
  ConnectionTestResult,
  CreatedApiKey,
  Folder,
  FolderCredential,
  FolderInput,
  GdriveOAuthResult,
  GdriveOAuthStart,
  Guideline,
  GuidelineInput,
  GuidelinesPreview,
  ImportMode,
  ImportReport,
  ImportSelection,
  JsonValue,
  MailAccount,
  MailAccountInput,
  Page,
  RestoreScheduled,
  RuleFromAction,
  RuleFromActionResult,
  SavedFile,
  ServerInfo,
  ServerStatus,
  Settings,
  SettingsPatch,
  Tag,
  TagInput,
  TagTargetKind,
  TagWithUsage,
  TelegramApprover,
  TelegramChat,
  TelegramChatAccess,
  TelegramLink,
  TelegramMessage,
  TelegramStatus,
  ToolInfo,
  ToolSettingsPatch,
  UpdateStatus,
} from "./types";

/** Argument object of a command without parameters. */
export type NoArgs = Record<string, never>;

export interface Commands {
  // ------------------------------------------------------------------ Queue (Coda)
  /** Filtered, paginated actions. Queue view: `{ statuses: ["pending"], oldest_first: true }`. */
  actions_list: { args: { filter: ActionFilter }; result: Page<Action> };
  action_get: { args: { id: string }; result: Action };
  /** Counts per status (badge, tray). */
  action_counts: { args: NoArgs; result: ActionCounts };
  /** Approve (`A`). Executes and resolves with the action after execution (done/failed). */
  action_approve: { args: { id: string; note?: string | null }; result: Action };
  /** Reject with an optional reason (`R`); the note is returned to the AI. */
  action_reject: { args: { id: string; note?: string | null }; result: Action };
  /** Validates edited args and regenerates summary + preview without saving (live preview in `E`). */
  action_preview_args: { args: { id: string; args: JsonValue }; result: ActionDraftPreview };
  /** Edit and approve (`E`): stores new args (original kept), re-validates, executes. */
  action_edit_approve: { args: { id: string; args: JsonValue; note?: string | null }; result: Action };
  /** Bulk approve: each action is approved and executed independently. */
  actions_approve_bulk: { args: { ids: string[] }; result: BulkResult };
  actions_reject_bulk: { args: { ids: string[]; note?: string | null }; result: BulkResult };
  /** "Approva sempre azioni come questa": creates a rule and approves this action too. */
  action_create_rule: { args: { id: string; how: RuleFromAction }; result: RuleFromActionResult };
  /** Global auto-approve switch (15 min / 1 hour / until turned off / off). */
  auto_approve_set: { args: { duration: AutoApproveDuration }; result: Settings };
  /** Pause (stop serving tool calls) / resume the MCP server. */
  server_set_paused: { args: { paused: boolean }; result: ServerStatus };

  // ------------------------------------------------------------------ Activity (Attività)
  activity_list: { args: { filter: ActivityFilter }; result: Page<ActivityEntry> };
  /** Native save dialog, writes every entry matching the filter (ignores limit/offset). */
  activity_export_csv: { args: { filter: ActivityFilter }; result: SavedFile | null };

  // ------------------------------------------------------------------ Email accounts
  mail_accounts_list: { args: NoArgs; result: MailAccount[] };
  mail_account_get: { args: { id: string }; result: MailAccount };
  /** `password` is stored encrypted in the vault. */
  mail_account_create: { args: { input: MailAccountInput; password?: string | null }; result: MailAccount };
  /** `password` null/absent = keep the stored one. */
  mail_account_update: {
    args: { id: string; input: MailAccountInput; password?: string | null };
    result: MailAccount;
  };
  mail_account_set_enabled: { args: { id: string; enabled: boolean }; result: MailAccount };
  /** Deletes the account, its password and the rules scoped to it. */
  mail_account_delete: { args: { id: string }; result: null };
  /** Tests a saved account (records last_check_*). */
  mail_account_test: { args: { id: string }; result: ConnectionTestResult };
  /** Tests unsaved settings (wizard). Without `password`, uses the stored one of `account_id`. */
  mail_account_test_settings: {
    args: { input: MailAccountInput; password?: string | null; account_id?: string | null };
    result: ConnectionTestResult;
  };

  // ------------------------------------------------------------------ Folders (Cartelle)
  categories_list: { args: NoArgs; result: Category[] };
  category_create: { args: { input: CategoryInput }; result: Category };
  category_update: { args: { id: string; input: CategoryInput }; result: Category };
  /** Fails with `conflict` if the category still contains folders. */
  category_delete: { args: { id: string }; result: null };
  /** New order (first = top); returns the reordered list. */
  categories_reorder: { args: { ids: string[] }; result: Category[] };
  folders_list: { args: NoArgs; result: Folder[] };
  folder_get: { args: { id: string }; result: Folder };
  folder_create: { args: { input: FolderInput; credential?: FolderCredential | null }; result: Folder };
  /** `credential` null/absent = keep the stored one. */
  folder_update: {
    args: { id: string; input: FolderInput; credential?: FolderCredential | null };
    result: Folder;
  };
  folder_set_enabled: { args: { id: string; enabled: boolean }; result: Folder };
  /** Deletes the folder configuration (never the files), its credential and rules. */
  folder_delete: { args: { id: string }; result: null };
  folder_test: { args: { id: string }; result: ConnectionTestResult };
  /** Tests unsaved settings. Without `credential`, uses the stored one of `folder_id`. */
  folder_test_settings: {
    args: { input: FolderInput; credential?: FolderCredential | null; folder_id?: string | null };
    result: ConnectionTestResult;
  };
  /** Native directory picker; null if cancelled. */
  pick_directory: { args: { title?: string | null }; result: string | null };
  /** Starts Google OAuth (loopback + PKCE) and opens the system browser. */
  gdrive_oauth_start: { args: { client_id: string; client_secret: string }; result: GdriveOAuthStart };
  /** Waits (up to ~5 minutes) for the browser callback; then use `{type:"gdrive_flow", flow_id}`. */
  gdrive_oauth_complete: { args: { flow_id: string }; result: GdriveOAuthResult };
  gdrive_oauth_cancel: { args: { flow_id: string }; result: null };

  // ------------------------------------------------------------------ Tools (Strumenti)
  /** Full catalog with current settings and tags. */
  tools_list: { args: NoArgs; result: ToolInfo[] };
  /** Enable/disable or change approval policy. System tools cannot be disabled. */
  tool_update: { args: { name: string; patch: ToolSettingsPatch }; result: ToolInfo };
  auto_rules_list: { args: NoArgs; result: AutoRule[] };
  auto_rule_update: { args: { id: string; input: AutoRuleInput }; result: AutoRule };
  auto_rule_set_enabled: { args: { id: string; enabled: boolean }; result: AutoRule };
  auto_rule_delete: { args: { id: string }; result: null };

  // ------------------------------------------------------------------ Guidelines (Linee guida)
  guidelines_list: { args: NoArgs; result: Guideline[] };
  guideline_create: { args: { input: GuidelineInput }; result: Guideline };
  guideline_update: { args: { id: string; input: GuidelineInput }; result: Guideline };
  guideline_set_enabled: { args: { id: string; enabled: boolean }; result: Guideline };
  guideline_delete: { args: { id: string }; result: null };
  guidelines_reorder: { args: { ids: string[] }; result: Guideline[] };
  /** How guidelines reach the AI: for a key (its visible tags) and/or an explicit tag set. */
  guidelines_preview: {
    args: { api_key_id?: string | null; tag_ids?: string[] | null };
    result: GuidelinesPreview;
  };

  // ------------------------------------------------------------------ Tags
  tags_list: { args: NoArgs; result: TagWithUsage[] };
  tag_create: { args: { input: TagInput }; result: Tag };
  tag_update: { args: { id: string; input: TagInput }; result: Tag };
  /** Builtin tags cannot be deleted (`conflict`). */
  tag_delete: { args: { id: string }; result: null };
  /** Replaces the tags of a tool / account / folder / guideline; returns the stored tag ids. */
  tags_set_for_target: {
    args: { target_kind: TagTargetKind; target_id: string; tag_ids: string[] };
    result: string[];
  };

  // ------------------------------------------------------------------ Keys and connection
  api_keys_list: { args: NoArgs; result: ApiKey[] };
  /** The plaintext key is in the result only this once. */
  api_key_create: { args: { input: ApiKeyInput }; result: CreatedApiKey };
  api_key_update: { args: { id: string; input: ApiKeyInput }; result: ApiKey };
  api_key_revoke: { args: { id: string }; result: ApiKey };
  api_key_delete: { args: { id: string }; result: null };
  /** Status, URLs and bridge path for the connection snippets. */
  server_info: { args: NoArgs; result: ServerInfo };
  /** Restarts the HTTP server (e.g. after changing port or LAN binding). */
  server_restart: { args: NoArgs; result: ServerStatus };

  // ------------------------------------------------------------------ Settings (Impostazioni)
  settings_get: { args: NoArgs; result: Settings };
  settings_update: { args: { patch: SettingsPatch }; result: Settings };
  /** Native save dialog; with `passphrase` (min 8 chars) secrets are included encrypted. */
  config_export: { args: { passphrase?: string | null }; result: SavedFile | null };
  /** Native open dialog; reads and previews the file without applying it. */
  config_import_pick: { args: NoArgs; result: ImportSelection | null };
  /** Applies a picked file. Wrong passphrase rejects with code `wrong_passphrase`. */
  config_import_apply: {
    args: { path: string; mode: ImportMode; passphrase?: string | null };
    result: ImportReport;
  };
  backup_now: { args: NoArgs; result: BackupInfo };
  backups_list: { args: NoArgs; result: BackupInfo[] };
  /** Schedules the restore for the next start; then offer `app_restart`. */
  backup_restore: { args: { file_name: string }; result: RestoreScheduled };
  /** Returns whether a restore was pending. */
  backup_restore_cancel: { args: NoArgs; result: boolean };
  app_info: { args: NoArgs; result: AppInfo };
  /** Opens the data directory in the system file manager. */
  open_data_dir: { args: NoArgs; result: null };
  /** Relaunches the app (needed after scheduling a restore). */
  app_restart: { args: NoArgs; result: null };

  // ------------------------------------------------------------------ Updates (Aggiornamenti)
  /** Current updater state. */
  update_status: { args: NoArgs; result: UpdateStatus };
  /** Manual check ("Controlla ora"): ignores the skipped version and reports errors. */
  update_check: { args: NoArgs; result: UpdateStatus };
  /** Only when a release is `available` (or its install failed): downloads with progress
   *  (`update-status`), verifies the signature, stops the MCP server, installs and relaunches.
   *  Rejects with `conflict` while an action is executing. */
  update_install: { args: NoArgs; result: UpdateStatus };
  /** "Salta questa versione": the automatic check will not announce it again. */
  update_skip_version: { args: NoArgs; result: UpdateStatus };
  /** "Più tardi": the release stays available, without further reminders in this run. */
  update_dismiss: { args: NoArgs; result: UpdateStatus };

  // ------------------------------------------------------------------ Telegram
  // Errors: `auth_failed` (token refused), `network`, `conflict` (webhook set, a different bot
  // than the configured one, bot not online, too many approvers), `invalid_input`, `not_found`.
  // Preferences go through `settings_update` (`telegram_*`), tags through `tags_set_for_target`
  // with `target_kind: "telegram_chat"`.
  /** Connection, bot identity, counts and the link code being waited for. */
  telegram_status: { args: NoArgs; result: TelegramStatus };
  /** Checks the token (getMe, no webhook), saves it in the vault and starts the service. The
   *  token never comes back. Replacing it is allowed only for the same bot. */
  telegram_connect: { args: { token: string }; result: TelegramStatus };
  /** Forgets the bot: token, approvers, chats, messages, their tags and rules. */
  telegram_disconnect: { args: NoArgs; result: TelegramStatus };
  /** getMe with the saved token and a test message to every approver. */
  telegram_test: { args: NoArgs; result: ConnectionTestResult };
  /** A new one-time code (8 characters, 10 minutes, single use); cancels the previous one.
   *  `conflict` unless the bot is online and fewer than 5 approvers are linked. */
  telegram_link_start: { args: NoArgs; result: TelegramLink };
  telegram_link_cancel: { args: NoArgs; result: null };
  telegram_approvers_list: { args: NoArgs; result: TelegramApprover[] };
  /** The buttons already sent to the approver stop working at once. */
  telegram_approver_revoke: { args: { id: string }; result: null };
  telegram_chats_list: { args: NoArgs; result: TelegramChat[] };
  /** `allowed` exposes the chat to the AI (within the key scopes); back to `pending` hides it
   *  and keeps its messages; `blocked` ignores it for good and deletes its messages. */
  telegram_chat_set_access: { args: { id: string; access: TelegramChatAccess }; result: TelegramChat };
  /** Forgets the chat and its messages. */
  telegram_chat_delete: { args: { id: string }; result: null };
  /** What the AI can read: the latest `limit` messages (default 50, max 500) older than the
   *  message `before`, oldest first. `total > items.length` = there are older ones. */
  telegram_messages_list: {
    args: { chat_id: string; limit?: number | null; before?: string | null };
    result: Page<TelegramMessage>;
  };
  telegram_messages_clear: { args: { chat_id: string }; result: null };
}

export type CommandName = keyof Commands;
export type CommandArgs<K extends CommandName> = Commands[K]["args"];
export type CommandResult<K extends CommandName> = Commands[K]["result"];

/** Backend -> UI events (Tauri `listen(name, e => e.payload)`). */
export interface AppEvents {
  /** Any change to the queue. Payload: fresh counts. */
  "queue-changed": ActionCounts;
  /** A new activity entry was logged. */
  "activity-added": ActivityEntry;
  /** MCP server status changed (start, stop, pause, error). */
  "server-status": ServerStatus;
  /** Settings changed (also from tray menu or auto-approve expiry). */
  "settings-changed": Settings;
  /** Updater state changed (check, progress, errors). */
  "update-status": UpdateStatus;
  /** Show the update dialog (tray entry "Aggiornamento disponibile…"). No payload. */
  "update-open": null;
  /** Telegram connection, approvers, chats or link code changed: refresh status and lists. */
  "telegram-status": TelegramStatus;
  /** An approver was linked with the one-time code. */
  "telegram-linked": TelegramApprover;
}

export type EventName = keyof AppEvents;
export type EventPayload<E extends EventName> = AppEvents[E];
