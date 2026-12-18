//! Queue (Coda): list, decide, edit, bulk, rules, auto-approve and pause.

use flusso_core::models::{
    Action, ActionCounts, ActionDraftPreview, ActionFilter, AutoApproveDuration, BulkFailure, BulkResult, Page,
    RuleFromAction, RuleFromActionResult, ServerStatus, Settings,
};
use serde_json::Value;
use tauri::State;

use super::clean_note;
use crate::error::{CmdError, CmdResult};
use crate::state::AppState;

#[tauri::command(rename_all = "snake_case")]
pub async fn actions_list(state: State<'_, AppState>, filter: ActionFilter) -> CmdResult<Page<Action>> {
    Ok(state.core()?.store.list_actions(&filter)?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn action_get(state: State<'_, AppState>, id: String) -> CmdResult<Action> {
    Ok(state.core()?.store.get_action(&id)?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn action_counts(state: State<'_, AppState>) -> CmdResult<ActionCounts> {
    Ok(state.core()?.store.action_counts()?)
}

/// Approves and executes; resolves with the action after execution (done / failed).
#[tauri::command(rename_all = "snake_case")]
pub async fn action_approve(state: State<'_, AppState>, id: String, note: Option<String>) -> CmdResult<Action> {
    Ok(state.core()?.engine.approve(&id, clean_note(note)).await?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn action_reject(state: State<'_, AppState>, id: String, note: Option<String>) -> CmdResult<Action> {
    Ok(state.core()?.engine.reject(&id, clean_note(note)).await?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn action_preview_args(state: State<'_, AppState>, id: String, args: Value) -> CmdResult<ActionDraftPreview> {
    Ok(state.core()?.engine.preview_args(&id, args).await?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn action_edit_approve(
    state: State<'_, AppState>,
    id: String,
    args: Value,
    note: Option<String>,
) -> CmdResult<Action> {
    Ok(state.core()?.engine.edit_and_approve(&id, args, clean_note(note)).await?)
}

/// Each action is approved and executed independently (concurrently); failures carry an
/// Italian message.
#[tauri::command(rename_all = "snake_case")]
pub async fn actions_approve_bulk(state: State<'_, AppState>, ids: Vec<String>) -> CmdResult<BulkResult> {
    let core = state.core()?;
    let ids = dedup(ids);
    let mut set = tokio::task::JoinSet::new();
    for (pos, id) in ids.iter().enumerate() {
        let engine = core.engine.clone();
        let id = id.clone();
        set.spawn(async move {
            let r = engine.approve(&id, None).await;
            (pos, id, r)
        });
    }
    let mut results = Vec::with_capacity(ids.len());
    while let Some(joined) = set.join_next().await {
        results.push(joined?);
    }
    results.sort_by_key(|(pos, _, _)| *pos);
    let mut out = BulkResult::default();
    for (_, id, r) in results {
        match r {
            Ok(_) => out.succeeded.push(id),
            Err(e) => out.failed.push(BulkFailure { id, error: CmdError::from(e).message().to_owned() }),
        }
    }
    Ok(out)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn actions_reject_bulk(
    state: State<'_, AppState>,
    ids: Vec<String>,
    note: Option<String>,
) -> CmdResult<BulkResult> {
    let core = state.core()?;
    let note = clean_note(note);
    let mut out = BulkResult::default();
    for id in dedup(ids) {
        match core.engine.reject(&id, note.clone()).await {
            Ok(_) => out.succeeded.push(id),
            Err(e) => out.failed.push(BulkFailure { id, error: CmdError::from(e).message().to_owned() }),
        }
    }
    Ok(out)
}

fn dedup(ids: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    ids.into_iter().filter(|id| seen.insert(id.clone())).collect()
}

/// "Approva sempre azioni come questa": creates the rule and approves this action too.
#[tauri::command(rename_all = "snake_case")]
pub async fn action_create_rule(
    state: State<'_, AppState>,
    id: String,
    how: RuleFromAction,
) -> CmdResult<RuleFromActionResult> {
    Ok(state.core()?.engine.create_rule_from_action(&id, &how).await?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn auto_approve_set(state: State<'_, AppState>, duration: AutoApproveDuration) -> CmdResult<Settings> {
    Ok(state.core()?.engine.set_auto_approve(duration)?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn server_set_paused(state: State<'_, AppState>, paused: bool) -> CmdResult<ServerStatus> {
    Ok(crate::error::localize_status(state.core()?.engine.set_paused(paused)?))
}

#[cfg(test)]
mod tests {
    #[test]
    fn dedup_keeps_order() {
        let v = super::dedup(vec!["b".into(), "a".into(), "b".into(), "c".into(), "a".into()]);
        assert_eq!(v, vec!["b", "a", "c"]);
    }
}
