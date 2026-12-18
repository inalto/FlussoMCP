//! Telegram bot: connection, approvers, chats exposed to the AI and their stored messages
//! (DESIGN.md section 11.12). The bot token enters with `telegram_connect` and never comes
//! back: no command, event or log line carries it.

use flusso_core::models::{
    ConnectionTestResult, Page, TelegramApprover, TelegramChat, TelegramChatAccess, TelegramLink, TelegramMessage,
    TelegramStatus,
};
use tauri::State;

use crate::error::CmdResult;
use crate::state::AppState;

#[tauri::command(rename_all = "snake_case")]
pub async fn telegram_status(state: State<'_, AppState>) -> CmdResult<TelegramStatus> {
    Ok(state.core()?.telegram.status())
}

/// Checks the token (`getMe`, no webhook), saves it in the vault and starts the service.
#[tauri::command(rename_all = "snake_case")]
pub async fn telegram_connect(state: State<'_, AppState>, token: String) -> CmdResult<TelegramStatus> {
    Ok(state.core()?.telegram.connect(&token).await?)
}

/// Forgets the bot: token, approvers, chats, messages, their tags and rules.
#[tauri::command(rename_all = "snake_case")]
pub async fn telegram_disconnect(state: State<'_, AppState>) -> CmdResult<TelegramStatus> {
    Ok(state.core()?.telegram.disconnect().await?)
}

/// `getMe` with the saved token and a test message to every approver.
#[tauri::command(rename_all = "snake_case")]
pub async fn telegram_test(state: State<'_, AppState>) -> CmdResult<ConnectionTestResult> {
    Ok(state.core()?.telegram.test().await)
}

/// A new one-time code to link an approver (cancels the previous one).
#[tauri::command(rename_all = "snake_case")]
pub async fn telegram_link_start(state: State<'_, AppState>) -> CmdResult<TelegramLink> {
    Ok(state.core()?.telegram.link_start()?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn telegram_link_cancel(state: State<'_, AppState>) -> CmdResult<()> {
    state.core()?.telegram.link_cancel();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub async fn telegram_approvers_list(state: State<'_, AppState>) -> CmdResult<Vec<TelegramApprover>> {
    Ok(state.core()?.store.list_telegram_approvers()?)
}

/// The buttons already sent to the approver stop working at once.
#[tauri::command(rename_all = "snake_case")]
pub async fn telegram_approver_revoke(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    Ok(state.core()?.telegram.revoke_approver(&id).await?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn telegram_chats_list(state: State<'_, AppState>) -> CmdResult<Vec<TelegramChat>> {
    Ok(state.core()?.store.list_telegram_chats()?)
}

/// `allowed` exposes the chat to the AI tools (within the key scopes); `blocked` ignores it
/// for good and deletes its stored messages.
#[tauri::command(rename_all = "snake_case")]
pub async fn telegram_chat_set_access(
    state: State<'_, AppState>,
    id: String,
    access: TelegramChatAccess,
) -> CmdResult<TelegramChat> {
    Ok(state.core()?.telegram.set_chat_access(&id, access)?)
}

/// Forgets the chat and its messages.
#[tauri::command(rename_all = "snake_case")]
pub async fn telegram_chat_delete(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    Ok(state.core()?.telegram.delete_chat(&id)?)
}

/// What the AI can read of a chat: the latest messages (older than `before`), oldest first.
#[tauri::command(rename_all = "snake_case")]
pub async fn telegram_messages_list(
    state: State<'_, AppState>,
    chat_id: String,
    limit: Option<u32>,
    before: Option<String>,
) -> CmdResult<Page<TelegramMessage>> {
    let core = state.core()?;
    core.store.get_telegram_chat(&chat_id)?;
    Ok(core.store.list_telegram_messages(&chat_id, limit, before.as_deref(), None)?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn telegram_messages_clear(state: State<'_, AppState>, chat_id: String) -> CmdResult<()> {
    Ok(state.core()?.telegram.clear_messages(&chat_id)?)
}
