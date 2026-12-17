//! Tools (Strumenti): catalog with settings and automatic rules.

use flusso_core::models::{AutoRule, AutoRuleInput, ToolInfo, ToolSettingsPatch};
use tauri::State;

use crate::error::CmdResult;
use crate::state::AppState;

#[tauri::command(rename_all = "snake_case")]
pub async fn tools_list(state: State<'_, AppState>) -> CmdResult<Vec<ToolInfo>> {
    Ok(state.core()?.engine.tools()?)
}

/// Enable / disable or change the approval policy. System tools cannot be disabled.
#[tauri::command(rename_all = "snake_case")]
pub async fn tool_update(state: State<'_, AppState>, name: String, patch: ToolSettingsPatch) -> CmdResult<ToolInfo> {
    Ok(state.core()?.engine.update_tool(&name, &patch)?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn auto_rules_list(state: State<'_, AppState>) -> CmdResult<Vec<AutoRule>> {
    Ok(state.core()?.store.list_auto_rules()?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn auto_rule_update(state: State<'_, AppState>, id: String, input: AutoRuleInput) -> CmdResult<AutoRule> {
    Ok(state.core()?.store.update_auto_rule(&id, &input)?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn auto_rule_set_enabled(state: State<'_, AppState>, id: String, enabled: bool) -> CmdResult<AutoRule> {
    Ok(state.core()?.store.set_auto_rule_enabled(&id, enabled)?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn auto_rule_delete(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    Ok(state.core()?.store.delete_auto_rule(&id)?)
}
