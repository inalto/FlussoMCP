//! In-app updates (see [`crate::updater`]): status, manual check, install, skip, later.

use tauri::State;

use crate::error::CmdResult;
use crate::updater::{Trigger, UpdateService, UpdateStatus};

#[tauri::command(rename_all = "snake_case")]
pub async fn update_status(updates: State<'_, UpdateService>) -> CmdResult<UpdateStatus> {
    Ok(updates.status())
}

/// Manual check ("Controlla ora"): also announces a skipped version and reports errors.
#[tauri::command(rename_all = "snake_case")]
pub async fn update_check(updates: State<'_, UpdateService>) -> CmdResult<UpdateStatus> {
    Ok(updates.check(Trigger::Manual).await)
}

/// Starts download + signature check + install + relaunch of the announced release (progress
/// via `update-status`). Refused while an action is executing.
#[tauri::command(rename_all = "snake_case")]
pub async fn update_install(updates: State<'_, UpdateService>) -> CmdResult<UpdateStatus> {
    updates.start_install()
}

/// "Salta questa versione".
#[tauri::command(rename_all = "snake_case")]
pub async fn update_skip_version(updates: State<'_, UpdateService>) -> CmdResult<UpdateStatus> {
    updates.skip()
}

/// "Più tardi": the release stays available, without further reminders in this run.
#[tauri::command(rename_all = "snake_case")]
pub async fn update_dismiss(updates: State<'_, UpdateService>) -> CmdResult<UpdateStatus> {
    Ok(updates.dismiss())
}
