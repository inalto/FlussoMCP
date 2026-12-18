//! API keys and connection info (Chiavi e connessione).

use std::path::{Path, PathBuf};

use flusso_core::models::{ApiKey, ApiKeyInput, CreatedApiKey, ServerInfo, ServerStatus};
use tauri::State;

use crate::error::CmdResult;
use crate::state::AppState;

#[tauri::command(rename_all = "snake_case")]
pub async fn api_keys_list(state: State<'_, AppState>) -> CmdResult<Vec<ApiKey>> {
    Ok(state.core()?.store.list_api_keys()?)
}

/// The plaintext key is in the result only this once (never logged).
#[tauri::command(rename_all = "snake_case")]
pub async fn api_key_create(state: State<'_, AppState>, input: ApiKeyInput) -> CmdResult<CreatedApiKey> {
    Ok(state.core()?.store.create_api_key(&input)?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn api_key_update(state: State<'_, AppState>, id: String, input: ApiKeyInput) -> CmdResult<ApiKey> {
    Ok(state.core()?.store.update_api_key(&id, &input)?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn api_key_revoke(state: State<'_, AppState>, id: String) -> CmdResult<ApiKey> {
    // Through the engine: the key's pending actions are cancelled and the queue refreshed.
    Ok(state.core()?.engine.revoke_api_key(&id)?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn api_key_delete(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    Ok(state.core()?.engine.delete_api_key(&id)?)
}

/// Candidate locations of the `flusso-bridge` executable for a given app executable:
/// next to it (Windows / Linux installs, `target/<profile>` in development) and, on macOS,
/// in the bundle's `Resources`.
pub(crate) fn bridge_candidates(exe: &Path) -> Vec<PathBuf> {
    let name = format!("flusso-bridge{}", std::env::consts::EXE_SUFFIX);
    let mut out = Vec::new();
    if let Some(dir) = exe.parent() {
        out.push(dir.join(&name));
        if let Some(contents) = dir.parent() {
            out.push(contents.join("Resources").join(&name));
        }
    }
    out
}

fn find_bridge() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    bridge_candidates(&exe).into_iter().find(|p| p.is_file()).map(|p| p.to_string_lossy().into_owned())
}

/// Status, URLs and bridge path for the connection snippets.
#[tauri::command(rename_all = "snake_case")]
pub async fn server_info(state: State<'_, AppState>) -> CmdResult<ServerInfo> {
    let mut info = crate::error::localize_info(state.core()?.engine.server_info());
    info.bridge_path = find_bridge();
    Ok(info)
}

/// Restarts the HTTP server (e.g. after changing port or LAN binding). A bind failure is
/// returned as an error and is also visible in the published status.
#[tauri::command(rename_all = "snake_case")]
pub async fn server_restart(state: State<'_, AppState>) -> CmdResult<ServerStatus> {
    Ok(crate::error::localize_status(state.core()?.engine.restart().await?))
}

#[cfg(test)]
mod tests {
    #[test]
    fn bridge_next_to_exe() {
        let exe = std::path::Path::new("/opt/app/bin/flussomcp");
        let c = super::bridge_candidates(exe);
        assert!(c[0].ends_with(format!("flusso-bridge{}", std::env::consts::EXE_SUFFIX)));
        assert!(c[0].starts_with("/opt/app/bin"));
        assert!(c[1].starts_with("/opt/app/Resources"));
    }
}
