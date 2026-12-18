# FlussoMCP — contracts for implementers

Companion of `docs/DESIGN.md` (the binding spec). This file says **who owns what** and the
**exact interfaces** between parts, so every agent can work in parallel. Contracts listed here
(`flusso-core`, `src/lib/api/types.ts`, `src/lib/api/commands.ts`, the engine API below) are
frozen: if one is wrong or missing, work around it locally and report it; do not edit files
you do not own.

## 1. Ownership

| Path | Owner | Notes |
|---|---|---|
| `Cargo.toml` (workspace), `rustfmt.toml`, `.gitignore`, `docs/CONTRACTS.md` | architect | see 1.1 for the two lines the shell agent edits |
| `crates/flusso-core/**` | architect | complete, tested; read only for others |
| `src/lib/api/types.ts`, `src/lib/api/commands.ts` | architect | pure types, read only for others |
| `crates/flusso-mail/**` | mail agent | implements `MailBackend` |
| `crates/flusso-files/**` | files agent | implements `StorageBackend` + Google OAuth |
| `crates/flusso-engine/**` | engine agent | catalog, approval engine, guidelines, MCP HTTP server |
| `crates/flusso-bridge/**` | bridge agent | stdio <-> HTTP binary, **no** workspace deps |
| `crates/flusso-telegram/**` | telegram agent | Bot API client (`HttpTelegram`) and `TelegramService`; depends on core + engine |
| `src-tauri/**` | desktop-shell agent | Tauri app, commands, tray, notifications, wiring |
| `src/**` except `src/lib/api/{types,commands}.ts`, `package.json`, Vite/Tailwind config, `index.html` | UI agents | the API client + in-memory mock live in `src/lib/api/` (other files) |
| `assets/**` | nobody | brand kit, never modify (copy what you need) |

### 1.1 Workspace notes
- Edition 2024, resolver 3, MSRV 1.95, license MIT. Shared deps in `[workspace.dependencies]`
  (`tokio`, `serde`, `serde_json`, `thiserror`, `async-trait`, `uuid`, `chrono`, `tracing`,
  `base64`, `sha2`, `tempfile`): use `dep.workspace = true` (add features locally with
  `features = [...]`). Other deps: `cargo add -p <your crate> <dep>`.
- **Desktop-shell agent**: in the root `Cargo.toml` uncomment `"src-tauri"` in `members` and the
  three `flusso-mail` / `flusso-files` / `flusso-engine` lines in `[workspace.dependencies]`
  (commented only because unused workspace deps warn). That is the only edit allowed there.
- `rustfmt.toml`: `max_width = 120`, `use_small_heuristics = "Max"`. Run `cargo fmt -p <crate>`.
- Check only your package: `cargo check -p <crate>`, `cargo test -p <crate>`,
  `cargo clippy -p <crate> --all-targets`.
- Tests that need a real data dir: `tempfile::tempdir()` + `DataPaths::at(dir)` +
  `SecretVault::open_file_only` (never touches the OS keychain). The env var
  `FLUSSO_DATA_DIR` overrides the data dir; `FLUSSO_VAULT_FILE_ONLY=1` disables the keychain.

## 2. `flusso-core` (crate `flusso_core`)

Re-exports at the root: `Store`, `SecretVault`, `VaultSecretSink`, `DataPaths`, `EventBus`,
`AppEvent`, `MailBackend`, `StorageBackend`, `StorageCtx`, `SecretSink`, `BackendError`,
`BackendResult`, `CoreError`, `ErrorPayload`, `AuthFailure`, `Result`, `Timestamp`, `now`,
`new_id`, `Zeroizing`, `VERSION`. Modules: `models`, `store`, `secrets`, `config`, `backend`,
`events`, `paths`, `util`, `error`.

### 2.1 Conventions
- Ids: UUID v7 strings (`new_id()`). Timestamps: `Timestamp = chrono::DateTime<Utc>`, JSON
  RFC 3339 with millis and `Z`; `now()` is truncated to millis.
- JSON is snake_case; `src/lib/api/types.ts` mirrors `models.rs` exactly.
- Builtin tags have fixed ids: `TAG_EMAIL_ID`, `TAG_FILE_ID`, `TAG_SYSTEM_ID`
  (`00000000-0000-7000-8000-00000000000{1,2,3}`). Default categories: `CATEGORY_DOCUMENTS_ID`,
  `CATEGORY_PROJECTS_ID`, `CATEGORY_ARCHIVE_ID`.
- Secret references: `models::mail_secret_ref(account_id)` = `mail:<id>`,
  `models::folder_secret_ref(folder_id)` = `folder:<id>`. Mail: the password. WebDAV: the
  password. Google Drive: an opaque JSON owned by `flusso-files` (client secret + tokens).
- Errors: `CoreError` (has `Backend(BackendError)` via `From`) and `BackendError`
  (JSON `{"code","detail"}`). Every Tauri command returns `Result<T, ErrorPayload>` where
  `ErrorPayload { code, message }` implements `From<CoreError>` and `From<BackendError>`.
  Extra shell codes: `cancelled`, `internal`.
- Nothing logs secrets. `FolderCredential` and `StorageCtx` have redacting `Debug`.

### 2.2 `Store` (`store` module)
`Store` is `Clone + Send + Sync` (one `rusqlite::Connection` behind `Arc<Mutex>`). Each method
is a short synchronous call: call it directly from async code (never hold anything across an
`.await` — methods take no futures). Wrap `config::backup_now`, `export_config` and
`purge_*` in `tokio::task::spawn_blocking` if you want them off the runtime threads.
All "get" methods return `CoreError::NotFound` when missing; unique-name clashes return
`CoreError::Conflict`; validation failures `CoreError::InvalidInput`.

| Area | Methods |
|---|---|
| open | `Store::open(path)`, `Store::open_in_memory()`, `path()`, `schema_version()` (WAL, foreign keys, migrations via `user_version`, idempotent seeds) |
| settings | `get_settings() -> Settings`, `update_settings(&SettingsPatch) -> Settings` (validated), `set_server_paused(bool) -> Settings`, `set_auto_approve(AutoApprove) -> Settings`, `get_setting_value(key) -> Option<Value>`, `set_setting_value(key, &Value)` (any key; `internal.*` free for bookkeeping). Keys in `store::setting_keys`. `store::MAX_WAIT_SECONDS = 45` (= the engine's per-call cap; stored/imported larger values are clamped). |
| tags | `list_tags`, `list_tags_with_usage -> Vec<TagWithUsage>`, `get_tag`, `find_tag_by_name` (case-insensitive), `tag_ids_by_names(&[String])`, `create_tag(&TagInput)`, `update_tag(id, &TagInput)`, `delete_tag` (builtin -> `Conflict`), `set_tags_for_target(kind, target_id, &[tag_id]) -> Vec<String>`, `tags_for_target(kind, id)`, `tag_map(kind) -> HashMap<target_id, Vec<tag_id>>`, `targets_with_tag(kind, tag_id)`, `list_taggings` |
| mail accounts | `list_mail_accounts`, `get_mail_account`, `create_mail_account(&MailAccountInput)`, `update_mail_account(id, &input)`, `set_mail_account_enabled`, `set_mail_account_secret_ref(id, Option<&str>)`, `record_mail_account_check(id, ok, error)`, `delete_mail_account` (also deletes its secret row, taggings and rules scoped to it) |
| categories | `list_categories` (by `sort`), `get_category`, `create_category`, `update_category`, `delete_category` (`Conflict` if not empty), `reorder_categories(&[id]) -> Vec<Category>` |
| folders | `list_folders`, `get_folder`, `find_folder(id_or_name) -> Option<Folder>`, `create_folder(&FolderInput)` (local path must be absolute), `update_folder`, `set_folder_enabled`, `set_folder_config(id, &FolderConfig)`, `set_folder_secret_ref`, `delete_folder` (secret, taggings, rules too) |
| api keys | `create_api_key(&ApiKeyInput) -> CreatedApiKey` (plaintext once), `list_api_keys`, `list_api_key_records` (with hash), `get_api_key`, `update_api_key(id, &ApiKeyInput)`, `revoke_api_key`, `delete_api_key` (also its rules), `verify_api_key(plaintext) -> ApiKey` (constant-time hash compare; `CoreError::Auth(AuthFailure::{Malformed,Unknown,Revoked,Expired})`; updates `last_used_at`), `verify_api_key_at(plaintext, at)`. Helpers `store::hash_api_key`, `store::API_KEY_PREFIX`. |
| tools | `ensure_tools_registered(&[ToolRegistration]) -> Vec<new names>` (first sight: enabled + `ask` + default tags; later the user's choices win), `get_tool_settings(tool)` (defaults if missing), `list_tool_settings`, `set_tool_settings`, `update_tool_settings(tool, &ToolSettingsPatch)` |
| auto rules | `list_auto_rules`, `get_auto_rule`, `create_auto_rule(&AutoRuleInput)`, `update_auto_rule`, `set_auto_rule_enabled`, `delete_auto_rule`, `find_matching_rule(tool, key_id, resource_kind, resource_id) -> Option<AutoRule>` (enabled only, most specific wins, `None` fields are wildcards), `record_rule_hit(id)`, `create_rule_from_action(action_id, &RuleFromAction)` |
| actions | `insert_action(&NewAction) -> Action` (`decision: Some(DecidedBy)` stores it directly as `approved`), `get_action`, `list_actions(&ActionFilter) -> Page<Action>`, `action_counts() -> ActionCounts`, and conditional transitions returning `bool` (= the row changed): `approve_action(id, &DecidedBy, note)` (pending & not overdue -> approved), `reject_action`, `cancel_action(id, Some(key_id), note)`, `mark_action_executing(id)` (approved -> executing: **only the caller that gets `true` executes**), `complete_action(id, Ok(&Value) / Err(&str))` (executing -> done/failed), `update_pending_action_args(id, &ActionArgsUpdate)` (keeps the first `original_args`), `expire_overdue_actions(now) -> Vec<id>`, `fail_stale_actions() -> Vec<id>` (startup: executing/approved -> failed with `store::INTERRUPTED_ERROR`), `purge_actions_before(ts)` |
| activity | `insert_activity(&NewActivity) -> ActivityEntry`, `get_activity`, `list_activity(&ActivityFilter) -> Page<ActivityEntry>`, `purge_activity_before(ts)` |
| guidelines | `list_guidelines`, `get_guideline`, `create_guideline(&GuidelineInput)` (scope `tags` needs >= 1 tag; `global` ignores tags), `update_guideline`, `set_guideline_enabled`, `delete_guideline`, `reorder_guidelines(&[id])`, `applicable_guidelines(&[tag_id]) -> Vec<Guideline>` (enabled; all global + tag-scoped sharing a tag; in order) |
| raw secrets | `put_secret_raw`, `get_secret_raw`, `delete_secret_raw`, `list_secret_refs` (use the vault instead) |

Pagination: `limit` default 50, max 500; `Page { items, total, limit, offset }`.

### 2.3 `SecretVault` (`secrets` module)
- `SecretVault::open(store, &paths)`: master key from OS keychain (`keyring` 4, default
  feature: Windows Credential Manager, macOS Keychain, Linux Secret Service via pure-Rust
  `zbus` — no system dev packages) or `master.key` (0600) in the data dir. Generates one on
  first run. Errors with `CoreError::MasterKey` if the key is missing/mismatched while secrets
  exist (a canary detects it): the UI should offer `SecretVault::reset_master_key(store, &paths)`
  (wipes secrets, clears `secret_ref`s).
- `SecretVault::open_file_only(store, &paths)` (tests / portable), `SecretVault::with_key(store, [u8; 32])` (unit tests).
- `put(ref, value)`, `get(ref) -> Option<Zeroizing<String>>`, `delete(ref) -> bool`,
  `contains(ref)`, `source() -> MasterKeySource`, `sink(ref) -> VaultSecretSink` (a
  `SecretSink` for `StorageCtx`).

### 2.4 `config` module
- `export_config(&store, Option<&vault>, Option<passphrase>) -> ConfigBundle` (passphrase >= 8
  chars includes secrets, Argon2id + XChaCha20-Poly1305), `write_bundle(path, &b)`,
  `read_bundle(path)`, `parse_bundle(json)`, `bundle_to_json`.
- `preview_import(&store, &bundle) -> ImportPreview`;
  `apply_import(&store, Option<&vault>, &bundle, ImportMode, Option<passphrase>) -> ImportReport`
  (one transaction; wrong passphrase -> `CoreError::WrongPassphrase`, nothing changed; runtime
  switches never imported). `ImportSelection { path, preview }` is the `config_import_pick` result.
- Backups: `backup_now(&store, &dir, keep) -> BackupInfo` (VACUUM INTO + rotation),
  `backup_if_due(&store, &dir, keep) -> Option<BackupInfo>` (once per local day),
  `list_backups(&dir)`, `rotate_backups`.
- Restore (two steps): `schedule_restore(&paths, file_name) -> RestoreScheduled` (validates);
  at next start **before** `Store::open`: `apply_pending_restore(&paths) -> Option<name>`
  (saves current DB as `pre-restore-*.db`, swaps files; marker removed even on error).
  `pending_restore(&paths)`, `cancel_restore(&paths)`.
- `activity_to_csv(&[ActivityEntry]) -> String` (RFC 4180, formula-injection safe).

### 2.5 Backends (`backend` module) — DESIGN section 7
```rust
#[async_trait] pub trait MailBackend: Send + Sync {
  test_connection(&MailAccount, secret: &str) -> BackendResult<ConnectionReport>;
  list_folders(..) -> Vec<MailFolder>;  search(.., &MailQuery) -> Vec<MailSummary>;
  fetch_summaries(.., folder, &[uid]) -> Vec<MailSummary>;
  read(.., folder, uid, &ReadMailOptions) -> MailMessage;
  prepare_reply(.., &ReplyRequest) -> OutgoingMail;   // builds reply/reply-all/forward, does not send
  send(.., &OutgoingMail) -> SendReceipt;  save_draft(.., &OutgoingMail) -> DraftReceipt;
  move_messages(.., folder, &[uid], destination) -> MoveReceipt;
  set_flags(.., folder, &[uid], &FlagChange) -> ();  delete_messages(.., folder, &[uid]) -> DeleteReceipt; // to Trash
}
#[async_trait] pub trait StorageBackend: Send + Sync {   // all methods take ctx: &StorageCtx<'_>
  test_connection -> ConnectionReport;  list(path) -> Vec<FileEntry>;  stat(path) -> Option<FileEntry>;
  read(path, max_bytes) -> FileBytes;  search(&FileSearchQuery) -> Vec<FileSearchHit>;
  write(path, &[u8], &WriteOptions) -> FileEntry;  mkdir(path, parents) -> FileEntry;
  rename(from, to, overwrite) -> FileEntry;  delete(path, recursive) -> ();
}
pub struct StorageCtx<'a> { folder: &'a Folder, secret: Option<&'a str>, secret_sink: &'a dyn SecretSink }
pub trait SecretSink: Send + Sync { fn update_secret(&self, new_secret: &str) -> BackendResult<()>; }
```
- Credential refresh: a backend that refreshes a credential (Google tokens) calls
  `ctx.secret_sink.update_secret(new_json)` immediately; the engine passes
  `vault.sink(folder_secret_ref(id))`. `NoopSecretSink` for local folders/tests.
- Paths are relative to the folder root, `/`-separated, `""` = root. Validate every input with
  `backend::normalize_rel_path` (rejects absolute, `C:\`, `..`, control chars ->
  `PathEscapesRoot`/`InvalidInput`); the local backend must also reject symlinks resolving
  outside the root. Helpers: `join_rel_path`, `parent_rel_path`, `file_name_of`.
- `FileContent::from_bytes(&FileBytes, allow_base64)` builds the `files_read` output.
- Timeouts: `backend::DEFAULT_NETWORK_TIMEOUT` (30 s) per network operation.
- Read-only folder (`access = read`) write attempts -> `BackendError::ReadOnly` (defence in depth; the engine checks first).

### 2.6 Events (`events` module)
`AppEvent::{QueueChanged(ActionCounts), ActivityAdded(ActivityEntry), ServerStatus(ServerStatus), SettingsChanged(Settings)}`;
`event.name()` -> `queue-changed` | `activity-added` | `server-status` | `settings-changed`;
`event.payload()` -> JSON. `EventBus::new(cap)` / `default()`, `publish(ev)` (never blocks),
`subscribe() -> broadcast::Receiver<AppEvent>` (on `Lagged`, just refresh).

## 3. Crate APIs other agents build against (implement exactly)

### 3.1 `flusso-mail` (mail agent)
`pub struct ImapSmtpBackend; impl ImapSmtpBackend { pub fn new() -> Self }` + `impl MailBackend`
(also `Default`). rustls only, no OpenSSL.

### 3.2 `flusso-files` (files agent)
- `pub struct FilesBackend; impl FilesBackend { pub fn new() -> Self }` + `impl StorageBackend`
  dispatching on `ctx.folder.provider()` (local / WebDAV / Google Drive).
- `pub mod gdrive_oauth` with `pub struct OAuthFlows` (`Clone + Send + Sync`, `new()`):
  - `async fn start(&self, client_id: &str, client_secret: &str) -> BackendResult<models::GdriveOAuthStart>`
    (loopback listener on 127.0.0.1 + PKCE; does **not** open the browser — the shell does);
  - `async fn complete(&self, flow_id: &str) -> BackendResult<GdriveAuthorized>` where
    `pub struct GdriveAuthorized { pub account_email: Option<String>, pub secret: String }`
    (`secret` = the JSON to store under `folder_secret_ref`; waits up to 5 min, `Timeout` after);
  - `fn cancel(&self, flow_id: &str)`.

### 3.3 `flusso-engine` (engine agent)
`Engine` is `Clone + Send + Sync`. Errors are `CoreError` (backend errors via `CoreError::Backend`).
```rust
impl Engine {
  pub fn new(store: Store, vault: SecretVault, mail: Arc<dyn MailBackend>,
             storage: Arc<dyn StorageBackend>, events: EventBus) -> Self;
  // lifecycle
  pub async fn start(&self) -> Result<ServerStatus>;   // ensure_tools_registered, bind per settings,
                                                       // background sweeps (expiry every 30 s, auto-approve end
                                                       // -> SettingsChanged), emits ServerStatus
  pub async fn stop(&self);
  pub async fn restart(&self) -> Result<ServerStatus>; // after port / bind_lan change
  pub fn status(&self) -> ServerStatus;
  pub fn server_info(&self) -> ServerInfo;             // bridge_path = None (the shell fills it)
  pub fn set_paused(&self, paused: bool) -> Result<ServerStatus>;
  pub fn set_auto_approve(&self, d: AutoApproveDuration) -> Result<Settings>;
  // queue (all publish QueueChanged / ActivityAdded as needed)
  pub async fn approve(&self, id: &str, note: Option<String>) -> Result<Action>;      // runs it, returns final state
  pub async fn reject(&self, id: &str, note: Option<String>) -> Result<Action>;
  pub async fn preview_args(&self, id: &str, args: Value) -> Result<ActionDraftPreview>;
  pub async fn edit_and_approve(&self, id: &str, args: Value, note: Option<String>) -> Result<Action>;
  pub async fn approve_bulk(&self, ids: &[String]) -> BulkResult;
  pub async fn reject_bulk(&self, ids: &[String], note: Option<String>) -> BulkResult;
  pub async fn create_rule_from_action(&self, id: &str, how: &RuleFromAction) -> Result<RuleFromActionResult>; // + approves it; returns the rule and the final action (no rule if the action is no longer pending)
  // catalog & guidelines
  pub fn tools(&self) -> Result<Vec<ToolInfo>>;
  pub fn update_tool(&self, name: &str, patch: &ToolSettingsPatch) -> Result<ToolInfo>;
  pub fn guidelines_preview(&self, api_key_id: Option<&str>, tag_ids: Option<&[String]>) -> Result<GuidelinesPreview>;
  // connection tests (secret None = use the stored one, if the item is saved)
  pub async fn test_mail_account(&self, account: &MailAccount, password: Option<&str>) -> ConnectionTestResult;
  pub async fn test_folder(&self, folder: &Folder, secret: Option<&str>) -> ConnectionTestResult;
  pub fn publish_queue_changed(&self);
}
```
For unsaved settings use `MailAccountInput::to_unsaved_account()` / `FolderInput::to_unsaved_folder()`.
The engine must not depend on `flusso-mail`/`flusso-files` (only on core).

### 3.4 `flusso-bridge` (bridge agent)
Binary `flusso-bridge`, no workspace deps. CLI `--url` / `--key` or env `FLUSSO_URL` /
`FLUSSO_API_KEY` (default url `http://127.0.0.1:7411/mcp`). DESIGN section 6.

### 3.5 `flusso-telegram` (DESIGN section 11)
Core side (`flusso_core::telegram`): `#[async_trait] trait TelegramApi` (`get_me`, `get_webhook_info`,
`get_updates(token, offset, timeout_secs)`, `send_message`, `edit_message`, `answer_callback`,
`set_commands`), wire types `TgUpdate`/`TgUpdateKind`/`TgMessage`/`TgCallback`/`TgOutgoing`/`TgEdit`/`TgSent`,
`TgError { Unauthorized, Conflict, RetryAfter(secs), Forbidden, BadRequest, Server(status), Network, Timeout, Protocol }`,
`TELEGRAM_SECRET_REF = "telegram:bot"` (the only place the token lives). Every method takes the token as
an argument: implementations keep no copy. Tests use the `FakeTelegram` of
`crates/flusso-engine/tests/common/telegram.rs`; nothing in the test suite reaches `api.telegram.org`.

Store (`store/telegram.rs`, migrations `0002_telegram.sql` and `0003_telegram_labels.sql`):
approvers (max 5), known chats (`pending | allowed | blocked`; `title` is frozen while a chat is
allowed, `current_title` is the live name, exposed as `TelegramChat.live_title` when different),
stored messages of allowed chats, approval notices with their callback nonces (`dirty_since` = first
failed edit; `telegram_notice_edit_failed`, `forget_telegram_notice`), runtime keys (bot identity,
update offset, `needs_review`).

Engine: `engine.set_telegram(Arc<dyn TelegramApi>)` gives the executor of `telegram_send_message`
its client; `approve_as` / `reject_as` / `set_paused_as(&Decider, ..)` are what the bot calls
(`Decider::telegram(&approver)` -> `decided_by = "telegram:<id>"`, `decided_by_name`);
`log_activity`. Tools `telegram_list_chats`, `telegram_read_messages` (read) and
`telegram_send_message` (execute, always queued with a `TelegramPreview`), visible only to keys whose
`scopes.telegram` allows them. What comes from a chat is third-party text: read results carry
`untrusted_content: true` and a notice.

`flusso_telegram`: `HttpTelegram::new()` (reqwest, no redirects, token only in the URL path, errors
built with `without_url()` and scrubbed), `TelegramService::new(engine, vault, api, ServiceConfig)`
with `start()`, `stop().await`, `stop_and_hold().await` / `release().await` (stopped on purpose:
nothing restarts it until released), `refresh().await`, `status()`, `connect(token)`, `disconnect()`,
`test()`, `link_start()`, `link_cancel()`, `revoke_approver(id)`, `set_chat_access(id, access)`,
`delete_chat(id)`, `clear_messages(chat_id)`, `notify_update(version)`; `ServiceError::code()` is
the `ApiError.code` (`auth_failed`, `network`, `conflict`, `invalid_input`, or the core error's).

## 4. Desktop shell (`src-tauri`) wiring

Startup sequence:
1. `paths = DataPaths::resolve()?; paths.ensure()?` (logs to `paths.logs_dir()`).
2. `config::apply_pending_restore(&paths)` (log the outcome; continue on error).
3. `store = Store::open(paths.db_path())?`.
4. `vault = SecretVault::open(store.clone(), &paths)` — on `CoreError::MasterKey` show a
   recovery dialog offering `SecretVault::reset_master_key`.
5. `store.fail_stale_actions()?; store.expire_overdue_actions(now())?`.
6. If `settings.backup.auto`: `config::backup_if_due(&store, &paths.backups_dir(), settings.backup.keep)` in `spawn_blocking`.
7. `bus = EventBus::default()`; `engine = Engine::new(store, vault, Arc::new(ImapSmtpBackend::new()), Arc::new(FilesBackend::new()), bus.clone())`; `engine.start().await`.
8. Forward `bus.subscribe()` to the webview: `app.emit(ev.name(), ev.payload())`; update tray
   (amber dot when `pending > 0`) and notifications on `QueueChanged` increases.

Telegram: `Core.telegram = telegram::build(&engine, &vault)` (also calls `engine.set_telegram`);
`core.telegram.start()` after `engine.start()`; `refresh()` when `SettingsChanged` carries different
Telegram preferences, and after `config_import_apply`; on quit and in `updater::install()` the
service is stopped with `stop_and_hold()` (no approval arrives while the app is being replaced, and
no settings change restarts it) and `release()`d if the install fails; `notify_update(version)` when
a release is announced.

Commands: every entry of `src/lib/api/commands.ts` (table below), declared as
`#[tauri::command(rename_all = "snake_case")]`, returning `Result<T, ErrorPayload>`.
Settings changes made by commands publish `AppEvent::SettingsChanged`.
Credentials: `mail_account_create/update` with `password` -> `vault.put(mail_secret_ref(id), pw)` +
`store.set_mail_account_secret_ref`. Folders: `FolderCredential::Password` likewise;
`GdriveFlow { flow_id }` -> `OAuthFlows::complete` result `secret` -> vault, and
`account_email` into the folder config via `set_folder_config`.

## 5. Tauri commands (mirror of `commands.ts`)

| Command | Args | Result |
|---|---|---|
| `actions_list` | `{filter: ActionFilter}` | `Page<Action>` |
| `action_get` | `{id}` | `Action` |
| `action_counts` | `{}` | `ActionCounts` |
| `action_approve` | `{id, note?}` | `Action` (after execution; `conflict` while an update is being installed) |
| `action_reject` | `{id, note?}` | `Action` |
| `action_preview_args` | `{id, args}` | `ActionDraftPreview` |
| `action_edit_approve` | `{id, args, note?}` | `Action` |
| `actions_approve_bulk` | `{ids}` | `BulkResult` |
| `actions_reject_bulk` | `{ids, note?}` | `BulkResult` |
| `action_create_rule` | `{id, how: RuleFromAction}` | `RuleFromActionResult` (`{rule, action}`) |
| `auto_approve_set` | `{duration: "off"\|"15m"\|"1h"\|"forever"}` | `Settings` |
| `server_set_paused` | `{paused}` | `ServerStatus` |
| `activity_list` | `{filter: ActivityFilter}` | `Page<ActivityEntry>` |
| `activity_export_csv` | `{filter}` | `SavedFile \| null` (save dialog) |
| `mail_accounts_list` | `{}` | `MailAccount[]` |
| `mail_account_get` | `{id}` | `MailAccount` |
| `mail_account_create` | `{input: MailAccountInput, password?}` | `MailAccount` |
| `mail_account_update` | `{id, input, password?}` (absent = keep) | `MailAccount` |
| `mail_account_set_enabled` | `{id, enabled}` | `MailAccount` |
| `mail_account_delete` | `{id}` | `null` |
| `mail_account_test` | `{id}` | `ConnectionTestResult` |
| `mail_account_test_settings` | `{input, password?, account_id?}` | `ConnectionTestResult` |
| `categories_list` | `{}` | `Category[]` |
| `category_create` | `{input: CategoryInput}` | `Category` |
| `category_update` | `{id, input}` | `Category` |
| `category_delete` | `{id}` | `null` |
| `categories_reorder` | `{ids}` | `Category[]` |
| `folders_list` | `{}` | `Folder[]` |
| `folder_get` | `{id}` | `Folder` |
| `folder_create` | `{input: FolderInput, credential?: FolderCredential}` | `Folder` |
| `folder_update` | `{id, input, credential?}` (absent = keep) | `Folder` |
| `folder_set_enabled` | `{id, enabled}` | `Folder` |
| `folder_delete` | `{id}` | `null` |
| `folder_test` | `{id}` | `ConnectionTestResult` |
| `folder_test_settings` | `{input, credential?, folder_id?}` | `ConnectionTestResult` |
| `pick_directory` | `{title?}` | `string \| null` |
| `gdrive_oauth_start` | `{client_id, client_secret}` | `GdriveOAuthStart` (browser opened) |
| `gdrive_oauth_complete` | `{flow_id}` | `GdriveOAuthResult` |
| `gdrive_oauth_cancel` | `{flow_id}` | `null` |
| `tools_list` | `{}` | `ToolInfo[]` |
| `tool_update` | `{name, patch: ToolSettingsPatch}` | `ToolInfo` |
| `auto_rules_list` | `{}` | `AutoRule[]` |
| `auto_rule_update` | `{id, input: AutoRuleInput}` | `AutoRule` |
| `auto_rule_set_enabled` | `{id, enabled}` | `AutoRule` |
| `auto_rule_delete` | `{id}` | `null` |
| `guidelines_list` | `{}` | `Guideline[]` |
| `guideline_create` | `{input: GuidelineInput}` | `Guideline` |
| `guideline_update` | `{id, input}` | `Guideline` |
| `guideline_set_enabled` | `{id, enabled}` | `Guideline` |
| `guideline_delete` | `{id}` | `null` |
| `guidelines_reorder` | `{ids}` | `Guideline[]` |
| `guidelines_preview` | `{api_key_id?, tag_ids?}` | `GuidelinesPreview` |
| `tags_list` | `{}` | `TagWithUsage[]` |
| `tag_create` | `{input: TagInput}` | `Tag` |
| `tag_update` | `{id, input}` | `Tag` |
| `tag_delete` | `{id}` | `null` |
| `tags_set_for_target` | `{target_kind, target_id, tag_ids}` | `string[]` |
| `api_keys_list` | `{}` | `ApiKey[]` |
| `api_key_create` | `{input: ApiKeyInput}` | `CreatedApiKey` |
| `api_key_update` | `{id, input}` | `ApiKey` |
| `api_key_revoke` | `{id}` | `ApiKey` |
| `api_key_delete` | `{id}` | `null` |
| `server_info` | `{}` | `ServerInfo` |
| `server_restart` | `{}` | `ServerStatus` |
| `settings_get` | `{}` | `Settings` |
| `settings_update` | `{patch: SettingsPatch}` | `Settings` |
| `config_export` | `{passphrase?}` | `SavedFile \| null` (save dialog) |
| `config_import_pick` | `{}` | `ImportSelection \| null` (open dialog) |
| `config_import_apply` | `{path, mode: "merge"\|"replace", passphrase?}` | `ImportReport` |
| `backup_now` | `{}` | `BackupInfo` |
| `backups_list` | `{}` | `BackupInfo[]` |
| `backup_restore` | `{file_name}` | `RestoreScheduled` |
| `backup_restore_cancel` | `{}` | `boolean` |
| `app_info` | `{}` | `AppInfo` |
| `open_data_dir` | `{}` | `null` |
| `app_restart` | `{}` | `null` |
| `update_status` | `{}` | `UpdateStatus` |
| `update_check` | `{}` | `UpdateStatus` (manual: ignores the skipped version, reports errors) |
| `update_install` | `{}` | `UpdateStatus` (starts download + signature check + install + relaunch; `conflict` while actions are executing; from then on approvals are held until the restart or a failure, and the UI follows `update-status` only, not this reply) |
| `update_skip_version` | `{}` | `UpdateStatus` (stores `updates.skipped_version`, state `idle`) |
| `update_dismiss` | `{}` | `UpdateStatus` ("later": no more reminders for this version in this run) |
| `telegram_status` | `{}` | `TelegramStatus` |
| `telegram_connect` | `{ token }` | `TelegramStatus` (getMe + no webhook, then vault; `auth_failed`, `network`, `conflict` for a webhook or a different bot, `invalid_input`; the token never comes back) |
| `telegram_disconnect` | `{}` | `TelegramStatus` (forgets token, approvers, chats, messages) |
| `telegram_test` | `{}` | `ConnectionTestResult` (`ok = false`, `error_code = "not_delivered"` when the bot answers but a test message did not reach an approver) |
| `telegram_link_start` | `{}` | `TelegramLink` (`conflict` unless online, fewer than 5 approvers and no other program used the bot in the last 10 minutes) |
| `telegram_link_cancel` | `{}` | `null` |
| `telegram_approvers_list` | `{}` | `TelegramApprover[]` |
| `telegram_approver_revoke` | `{ id }` | `null` |
| `telegram_chats_list` | `{}` | `TelegramChat[]` |
| `telegram_chat_set_access` | `{ id, access }` | `TelegramChat` (`blocked` deletes the stored messages; `allowed` freezes `title` at the name the chat has now) |
| `telegram_chat_delete` | `{ id }` | `null` |
| `telegram_messages_list` | `{ chat_id, limit?, before? }` | `Page<TelegramMessage>` (latest first page, oldest first inside it; `before` = id of the oldest message already shown, for the earlier page) |
| `telegram_messages_clear` | `{ chat_id }` | `null` |

Events (`AppEvents` in `commands.ts`): `queue-changed` -> `ActionCounts`,
`activity-added` -> `ActivityEntry`, `server-status` -> `ServerStatus`,
`settings-changed` -> `Settings`, `update-status` -> `UpdateStatus`, `update-open` -> `null`
(show the update dialog: tray entry), `telegram-status` -> `TelegramStatus` (connection,
approvers, chats or link code changed), `telegram-linked` -> `TelegramApprover`.

Telegram types added to `types.ts` (samples in the contract dump): `TelegramStatus`,
`TelegramConnection` (tagged by `state`), `TelegramBot`, `TelegramLink`, `TelegramApprover`,
`TelegramChat`, `TelegramMessage`, `TelegramPreview`, `TelegramScope`, `TelegramDetail`
(`TelegramLink.wrong_attempts`, `TelegramStatus.link_failure = "interrupted"`,
`TelegramChat.live_title`, `TelegramPreview.chat_username` / `chat_tg_id`). Extended:
`ApiKeyScopes.telegram` (`#[serde(default)]`: older keys and exports get no Telegram permission),
`DecidedBy` (`telegram:<approver id>`) with `Action.decided_by_name`, `ActivityEntry.origin` /
`actor` and `ActivityFilter.origin`, `ResourceKind` / `TagTargetKind` `telegram_chat`,
`TagUsage.telegram_chats`, `ImportCounts.telegram_chats`, `Settings.telegram`
(`enabled`, `detail`, `notify_updates`, `retention_days`) and the four `SettingsPatch.telegram_*`.

`UpdateStatus` is defined by the shell (`src-tauri/src/updater.rs`, DESIGN 9.1), JSON tagged by
`state`; `src-tauri/tests/update_contract.rs` writes its samples to `<dump>.desktop.json`, which
`scripts/check-contract.mjs` checks together with the core dump. Settings gained
`updates: { auto_check, skipped_version }` (`#[serde(default)]`, so older exports still import)
and `SettingsPatch.updates_auto_check`; `Store::set_skipped_update_version`.

## 6. Frontend
- Talk to the backend only through `src/lib/api/` using the `Commands` / `AppEvents` types
  (e.g. a generic `call<K extends CommandName>(name: K, args: CommandArgs<K>): Promise<CommandResult<K>>`).
- Outside Tauri (`!("__TAURI_INTERNALS__" in window)`) the same module uses an in-memory mock
  with realistic data implementing **every** command (check with `satisfies` against `Commands`).
- Errors are `ApiError { code, message }`; show `message`, branch on `code`
  (`wrong_passphrase`, `conflict`, `auth_failed`, `read_only`...).

### 6.1 Telegram (DESIGN 11.12, 11.13)
- Page `src/pages/telegram/` (route `#/telegram`, `mod+0`): tabs by `?tab=chats|bot` (default approvals);
  deep links `?setup=1` (wizard, only when no bot is saved) and `?link=1` (link an approver). Pure
  status logic lives in `src/lib/telegram.ts` (`bannerOf`, `needsAttention`, `canLink`, `tokenProblem`,
  `telegramScopeKind`...), covered by `src/lib/telegram.test.ts`.
- Hooks (`@/lib/api/hooks`): `useTelegramStatus`, `useTelegramApprovers`, `useTelegramChats`,
  `useTelegramMessages(chatId)`; writes through `useApiMutation("telegram_*")`, which invalidates the
  Telegram caches (and tags / keys where they are affected). The events `telegram-status`
  and `telegram-linked` refresh the same caches.
- The token is typed only in the wizard, sent once with `telegram_connect` and cleared from the
  component state as soon as the call ends; no command gives it back.
- Mock scenarios, chosen with the URL query `?telegram=` (combine with `?update=none` to keep the
  update dialog away): `ready` (default: bot online, 1 approver, 3 allowed chats, 2 new, 1 blocked),
  `empty` (no bot), `fresh` (bot saved, no approver), `unauthorized`, `conflict` (other consumer),
  `webhook`, `offline` (retry countdown), `disabled`, `review` (after an import), `link-wait`
  (nobody presses Start), `link-expired`, `link-attempts` (wrong codes arrive, then the code is
  cancelled), `link-interrupted` (another program uses the bot while the code waits), `test-blocked`
  (the test message is not delivered). In the mock token field a bot id made of
  one repeated digit picks the error: `000000:` refused, `111111:` network, `222222:` webhook,
  `999999:` a different bot (only when replacing). In `ready` linking succeeds after 4 s, a new chat
  appears after 25 s and a pending action is approved "from Telegram" now and then.
