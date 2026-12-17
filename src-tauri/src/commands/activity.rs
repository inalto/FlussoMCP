//! Activity log (Attività): list and CSV export.

use flusso_core::config;
use flusso_core::models::{ActivityEntry, ActivityFilter, Page, SavedFile};
use tauri::{AppHandle, State};

use super::dialogs;
use crate::error::{CmdError, CmdResult};
use crate::state::AppState;

/// Rows fetched per page while exporting (store maximum).
const EXPORT_PAGE: u32 = 500;

#[tauri::command(rename_all = "snake_case")]
pub async fn activity_list(state: State<'_, AppState>, filter: ActivityFilter) -> CmdResult<Page<ActivityEntry>> {
    Ok(state.core()?.store.list_activity(&filter)?)
}

/// Native save dialog, then writes every entry matching the filter (limit/offset ignored).
#[tauri::command(rename_all = "snake_case")]
pub async fn activity_export_csv(
    app: AppHandle,
    state: State<'_, AppState>,
    filter: ActivityFilter,
) -> CmdResult<Option<SavedFile>> {
    let core = state.core()?;
    let name = format!("flussomcp-attivita-{}.csv", chrono::Local::now().format("%Y%m%d-%H%M"));
    let Some(path) = dialogs::save_file(&app, "Esporta attività in CSV", &name, "CSV", &["csv"]).await? else {
        return Ok(None);
    };
    let store = core.store.clone();
    let target = path.clone();
    let count = tokio::task::spawn_blocking(move || -> CmdResult<usize> {
        let mut all = Vec::new();
        let mut offset = 0u32;
        loop {
            let page = store.list_activity(&ActivityFilter {
                limit: Some(EXPORT_PAGE),
                offset: Some(offset),
                ..filter.clone()
            })?;
            let n = page.items.len();
            all.extend(page.items);
            offset = offset.saturating_add(EXPORT_PAGE);
            if n < EXPORT_PAGE as usize || all.len() as u64 >= page.total {
                break;
            }
        }
        let csv = config::activity_to_csv(&all);
        std::fs::write(&target, csv)
            .map_err(|e| CmdError::new("io", format!("Impossibile scrivere {}: {e}", target.display())))?;
        Ok(all.len())
    })
    .await??;
    Ok(Some(SavedFile { path: path.to_string_lossy().into_owned(), count: Some(count as u64) }))
}
