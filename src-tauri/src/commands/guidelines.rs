//! Guidelines (Linee guida): CRUD, order and the preview of what reaches the AI.

use flusso_core::models::{Guideline, GuidelineInput, GuidelinesPreview};
use tauri::State;

use crate::error::CmdResult;
use crate::state::AppState;

#[tauri::command(rename_all = "snake_case")]
pub async fn guidelines_list(state: State<'_, AppState>) -> CmdResult<Vec<Guideline>> {
    Ok(state.core()?.store.list_guidelines()?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn guideline_create(state: State<'_, AppState>, input: GuidelineInput) -> CmdResult<Guideline> {
    Ok(state.core()?.store.create_guideline(&input)?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn guideline_update(state: State<'_, AppState>, id: String, input: GuidelineInput) -> CmdResult<Guideline> {
    Ok(state.core()?.store.update_guideline(&id, &input)?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn guideline_set_enabled(state: State<'_, AppState>, id: String, enabled: bool) -> CmdResult<Guideline> {
    Ok(state.core()?.store.set_guideline_enabled(&id, enabled)?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn guideline_delete(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    Ok(state.core()?.store.delete_guideline(&id)?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn guidelines_reorder(state: State<'_, AppState>, ids: Vec<String>) -> CmdResult<Vec<Guideline>> {
    Ok(state.core()?.store.reorder_guidelines(&ids)?)
}

/// How guidelines reach the AI for a key (its visible tags) and / or an explicit tag set.
#[tauri::command(rename_all = "snake_case")]
pub async fn guidelines_preview(
    state: State<'_, AppState>,
    api_key_id: Option<String>,
    tag_ids: Option<Vec<String>>,
) -> CmdResult<GuidelinesPreview> {
    let key = api_key_id.filter(|k| !k.is_empty());
    Ok(state.core()?.engine.guidelines_preview(key.as_deref(), tag_ids.as_deref())?)
}
