//! Settings, configuration export / import, backups and app-level commands.

use std::path::PathBuf;

use flusso_core::config::{self, BackupInfo, ImportMode, ImportReport, ImportSelection, RestoreScheduled};
use flusso_core::models::{AppInfo, SavedFile, Settings, SettingsPatch};
use flusso_core::{AppEvent, Zeroizing};
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

use super::dialogs;
use crate::error::{CmdError, CmdResult};
use crate::state::{AppState, Core};

fn server_changed(before: &Settings, after: &Settings) -> bool {
    before.server.port != after.server.port || before.server.bind_lan != after.server.bind_lan
}

/// After a change of port / LAN binding the server is restarted. A bind failure does not
/// fail the settings change: it is visible in the server status (`server-status` event).
async fn restart_if_needed(core: &Core, before: &Settings, after: &Settings) {
    if server_changed(before, after)
        && let Err(e) = core.engine.restart().await
    {
        tracing::warn!(error = %e, "MCP server restart after a settings change failed");
    }
}

#[tauri::command(rename_all = "snake_case")]
pub async fn settings_get(state: State<'_, AppState>) -> CmdResult<Settings> {
    Ok(state.core()?.store.get_settings()?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn settings_update(state: State<'_, AppState>, patch: SettingsPatch) -> CmdResult<Settings> {
    let core = state.core()?;
    let before = core.store.get_settings()?;
    let after = core.store.update_settings(&patch)?;
    core.engine.events().publish(AppEvent::SettingsChanged(after.clone()));
    restart_if_needed(&core, &before, &after).await;
    Ok(after)
}

fn passphrase(p: Option<String>) -> Option<Zeroizing<String>> {
    p.filter(|s| !s.is_empty()).map(Zeroizing::new)
}

/// Native save dialog; with `passphrase` (min 8 chars) secrets are included encrypted.
#[tauri::command(rename_all = "snake_case")]
pub async fn config_export(
    app: AppHandle,
    state: State<'_, AppState>,
    passphrase: Option<String>,
) -> CmdResult<Option<SavedFile>> {
    let core = state.core()?;
    let pass = self::passphrase(passphrase);
    if pass.as_ref().is_some_and(|p| p.chars().count() < 8) {
        return Err(CmdError::invalid("La passphrase deve avere almeno 8 caratteri."));
    }
    let name = format!("flussomcp-config-{}.flusso.json", chrono::Local::now().format("%Y%m%d"));
    let Some(path) =
        dialogs::save_file(&app, "Esporta la configurazione", &name, "Configurazione FlussoMCP", &["json"]).await?
    else {
        return Ok(None);
    };
    let path = with_flusso_extension(path);
    let (store, vault, target) = (core.store.clone(), core.vault.clone(), path.clone());
    tokio::task::spawn_blocking(move || -> CmdResult<()> {
        let bundle = config::export_config(&store, Some(&vault), pass.as_deref().map(String::as_str))?;
        config::write_bundle(&target, &bundle)?;
        Ok(())
    })
    .await??;
    Ok(Some(SavedFile { path: path.to_string_lossy().into_owned(), count: None }))
}

/// Some save dialogs drop the double extension: make sure the file ends in `.flusso.json`.
fn with_flusso_extension(path: PathBuf) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if name.to_ascii_lowercase().ends_with(".json") { path } else { path.with_file_name(format!("{name}.flusso.json")) }
}

/// Native open dialog; reads and previews the file without applying it.
#[tauri::command(rename_all = "snake_case")]
pub async fn config_import_pick(app: AppHandle, state: State<'_, AppState>) -> CmdResult<Option<ImportSelection>> {
    let core = state.core()?;
    let Some(path) =
        dialogs::open_file(&app, "Importa una configurazione", "Configurazione FlussoMCP", &["json"]).await?
    else {
        return Ok(None);
    };
    let store = core.store.clone();
    let target = path.clone();
    let preview = tokio::task::spawn_blocking(move || -> CmdResult<_> {
        let bundle = config::read_bundle(&target)?;
        Ok(config::preview_import(&store, &bundle)?)
    })
    .await??;
    Ok(Some(ImportSelection { path: path.to_string_lossy().into_owned(), preview }))
}

/// Applies a picked file in one transaction. Wrong passphrase -> `wrong_passphrase`.
#[tauri::command(rename_all = "snake_case")]
pub async fn config_import_apply(
    state: State<'_, AppState>,
    path: String,
    mode: ImportMode,
    passphrase: Option<String>,
) -> CmdResult<ImportReport> {
    let core = state.core()?;
    let pass = self::passphrase(passphrase);
    let before = core.store.get_settings()?;
    let (store, vault) = (core.store.clone(), core.vault.clone());
    let report = tokio::task::spawn_blocking(move || -> CmdResult<ImportReport> {
        let bundle = config::read_bundle(std::path::Path::new(&path))?;
        Ok(config::apply_import(&store, Some(&vault), &bundle, mode, pass.as_deref().map(String::as_str))?)
    })
    .await??;
    // A `replace` may drop tool settings: register the catalog again (user choices win).
    core.store.ensure_tools_registered(&flusso_engine::catalog::registrations())?;
    let after = core.store.get_settings()?;
    core.engine.events().publish(AppEvent::SettingsChanged(after.clone()));
    core.engine.publish_queue_changed();
    restart_if_needed(&core, &before, &after).await;
    // The import may have brought a bot, switched it off or asked for a review of approvers
    // and chats, whether or not the Telegram preferences changed.
    core.telegram.refresh().await;
    Ok(report)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn backup_now(state: State<'_, AppState>) -> CmdResult<BackupInfo> {
    let core = state.core()?;
    let keep = core.store.get_settings()?.backup.keep;
    let (store, dir) = (core.store.clone(), core.paths.backups_dir());
    Ok(tokio::task::spawn_blocking(move || config::backup_now(&store, &dir, keep)).await??)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn backups_list(state: State<'_, AppState>) -> CmdResult<Vec<BackupInfo>> {
    Ok(config::list_backups(&state.core()?.paths.backups_dir())?)
}

/// Schedules the restore for the next start (then the UI offers `app_restart`).
#[tauri::command(rename_all = "snake_case")]
pub async fn backup_restore(state: State<'_, AppState>, file_name: String) -> CmdResult<RestoreScheduled> {
    Ok(config::schedule_restore(&state.core()?.paths, &file_name)?)
}

/// Returns whether a restore was pending.
#[tauri::command(rename_all = "snake_case")]
pub async fn backup_restore_cancel(state: State<'_, AppState>) -> CmdResult<bool> {
    Ok(config::cancel_restore(&state.core()?.paths)?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn app_info(app: AppHandle, state: State<'_, AppState>) -> CmdResult<AppInfo> {
    let core = state.core()?;
    let p = &core.paths;
    Ok(AppInfo {
        name: app.package_info().name.clone(),
        version: app.package_info().version.to_string(),
        data_dir: p.root.to_string_lossy().into_owned(),
        db_path: p.db_path().to_string_lossy().into_owned(),
        backups_dir: p.backups_dir().to_string_lossy().into_owned(),
        vault: core.vault.source(),
        os: std::env::consts::OS.to_owned(),
        arch: std::env::consts::ARCH.to_owned(),
        pending_restore: config::pending_restore(p),
    })
}

/// Opens the data directory in the system file manager.
#[tauri::command(rename_all = "snake_case")]
pub async fn open_data_dir(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    let root = state.core()?.paths.root.to_string_lossy().into_owned();
    app.opener()
        .open_path(root, None::<&str>)
        .map_err(|e| CmdError::internal(format!("Impossibile aprire la cartella dei dati: {e}")))
}

/// Relaunches the app (needed after scheduling a restore). The MCP server is stopped on
/// exit by the run loop.
#[tauri::command(rename_all = "snake_case")]
pub async fn app_restart(app: AppHandle) -> CmdResult<()> {
    app.request_restart();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_extension() {
        assert_eq!(with_flusso_extension(PathBuf::from("/x/a.flusso.json")), PathBuf::from("/x/a.flusso.json"));
        assert_eq!(with_flusso_extension(PathBuf::from("/x/a")), PathBuf::from("/x/a.flusso.json"));
    }

    #[test]
    fn server_change_detection() {
        let a = Settings::default();
        let mut b = a.clone();
        assert!(!server_changed(&a, &b));
        b.server.port = 8000;
        assert!(server_changed(&a, &b));
    }
}
