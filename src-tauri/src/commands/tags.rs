//! Tags: CRUD with usage counts and assignment to tools / accounts / folders / guidelines.

use flusso_core::models::{Tag, TagInput, TagTargetKind, TagWithUsage};
use tauri::State;

use crate::error::CmdResult;
use crate::state::AppState;

#[tauri::command(rename_all = "snake_case")]
pub async fn tags_list(state: State<'_, AppState>) -> CmdResult<Vec<TagWithUsage>> {
    Ok(state.core()?.store.list_tags_with_usage()?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn tag_create(state: State<'_, AppState>, input: TagInput) -> CmdResult<Tag> {
    Ok(state.core()?.store.create_tag(&input)?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn tag_update(state: State<'_, AppState>, id: String, input: TagInput) -> CmdResult<Tag> {
    Ok(state.core()?.store.update_tag(&id, &input)?)
}

/// Builtin tags cannot be deleted (`conflict`).
#[tauri::command(rename_all = "snake_case")]
pub async fn tag_delete(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    Ok(state.core()?.store.delete_tag(&id)?)
}

/// Replaces the tags of a target; returns the stored tag ids.
#[tauri::command(rename_all = "snake_case")]
pub async fn tags_set_for_target(
    state: State<'_, AppState>,
    target_kind: TagTargetKind,
    target_id: String,
    tag_ids: Vec<String>,
) -> CmdResult<Vec<String>> {
    Ok(state.core()?.store.set_tags_for_target(target_kind, &target_id, &tag_ids)?)
}
