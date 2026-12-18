//! Tauri commands: one per entry of `Commands` in `src/lib/api/commands.ts`.
//!
//! Conventions (see the "Tauri argument naming" note in `docs/CONTRACTS.md`):
//! - every command is `#[tauri::command(rename_all = "snake_case")]`, so the argument keys
//!   sent by the UI are exactly the snake_case names written in `commands.ts`;
//! - every command is `async` and returns `CmdResult<T>`, which rejects with
//!   `{ code, message }` (Italian message);
//! - `null` results are `()`; dialogs resolve to `null` when cancelled.
//!
//! The list below is the single source of the invoke handler and of [`COMMAND_NAMES`]; a
//! test compares it (names and argument names) with `commands.ts`.

pub mod activity;
pub mod dialogs;
pub mod folders;
pub mod guidelines;
pub mod keys;
pub mod mail;
pub mod queue;
pub mod settings;
pub mod tags;
pub mod telegram;
pub mod tools;
pub mod updates;

macro_rules! app_commands {
    ($($module:ident :: $name:ident),* $(,)?) => {
        /// Names of every registered command (same order as the invoke handler).
        pub const COMMAND_NAMES: &[&str] = &[$(stringify!($name)),*];

        /// The invoke handler with every command.
        pub fn handler() -> impl Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool + Send + Sync + 'static {
            tauri::generate_handler![$($module::$name),*]
        }
    };
}

app_commands![
    // Queue
    queue::actions_list,
    queue::action_get,
    queue::action_counts,
    queue::action_approve,
    queue::action_reject,
    queue::action_preview_args,
    queue::action_edit_approve,
    queue::actions_approve_bulk,
    queue::actions_reject_bulk,
    queue::action_create_rule,
    queue::auto_approve_set,
    queue::server_set_paused,
    // Activity
    activity::activity_list,
    activity::activity_export_csv,
    // Email accounts
    mail::mail_accounts_list,
    mail::mail_account_get,
    mail::mail_account_create,
    mail::mail_account_update,
    mail::mail_account_set_enabled,
    mail::mail_account_delete,
    mail::mail_account_test,
    mail::mail_account_test_settings,
    // Folders
    folders::categories_list,
    folders::category_create,
    folders::category_update,
    folders::category_delete,
    folders::categories_reorder,
    folders::folders_list,
    folders::folder_get,
    folders::folder_create,
    folders::folder_update,
    folders::folder_set_enabled,
    folders::folder_delete,
    folders::folder_test,
    folders::folder_test_settings,
    folders::pick_directory,
    folders::gdrive_oauth_start,
    folders::gdrive_oauth_complete,
    folders::gdrive_oauth_cancel,
    // Tools
    tools::tools_list,
    tools::tool_update,
    tools::auto_rules_list,
    tools::auto_rule_update,
    tools::auto_rule_set_enabled,
    tools::auto_rule_delete,
    // Guidelines
    guidelines::guidelines_list,
    guidelines::guideline_create,
    guidelines::guideline_update,
    guidelines::guideline_set_enabled,
    guidelines::guideline_delete,
    guidelines::guidelines_reorder,
    guidelines::guidelines_preview,
    // Tags
    tags::tags_list,
    tags::tag_create,
    tags::tag_update,
    tags::tag_delete,
    tags::tags_set_for_target,
    // Keys and connection
    keys::api_keys_list,
    keys::api_key_create,
    keys::api_key_update,
    keys::api_key_revoke,
    keys::api_key_delete,
    keys::server_info,
    keys::server_restart,
    // Settings, config, backups, app
    settings::settings_get,
    settings::settings_update,
    settings::config_export,
    settings::config_import_pick,
    settings::config_import_apply,
    settings::backup_now,
    settings::backups_list,
    settings::backup_restore,
    settings::backup_restore_cancel,
    settings::app_info,
    settings::open_data_dir,
    settings::app_restart,
    // Telegram
    telegram::telegram_status,
    telegram::telegram_connect,
    telegram::telegram_disconnect,
    telegram::telegram_test,
    telegram::telegram_link_start,
    telegram::telegram_link_cancel,
    telegram::telegram_approvers_list,
    telegram::telegram_approver_revoke,
    telegram::telegram_chats_list,
    telegram::telegram_chat_set_access,
    telegram::telegram_chat_delete,
    telegram::telegram_messages_list,
    telegram::telegram_messages_clear,
    // Updates
    updates::update_status,
    updates::update_check,
    updates::update_install,
    updates::update_skip_version,
    updates::update_dismiss,
];

/// Trims an optional note; empty becomes `None`.
pub(crate) fn clean_note(note: Option<String>) -> Option<String> {
    note.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty())
}
