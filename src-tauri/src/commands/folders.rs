//! Folder categories, folders (local / Nextcloud / Google Drive), directory picker and the
//! Google OAuth flow. Credentials go straight into the vault; tokens never reach the UI.

use flusso_core::Zeroizing;
use flusso_core::models::{
    Category, CategoryInput, ConnectionTestResult, Folder, FolderConfig, FolderCredential, FolderInput, FolderProvider,
    GdriveOAuthResult, GdriveOAuthStart, folder_secret_ref,
};
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

use super::dialogs;
use crate::error::{CmdError, CmdResult};
use crate::state::{AppState, Core};

// ------------------------------------------------------------------------------ categories

#[tauri::command(rename_all = "snake_case")]
pub async fn categories_list(state: State<'_, AppState>) -> CmdResult<Vec<Category>> {
    Ok(state.core()?.store.list_categories()?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn category_create(state: State<'_, AppState>, input: CategoryInput) -> CmdResult<Category> {
    Ok(state.core()?.store.create_category(&input)?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn category_update(state: State<'_, AppState>, id: String, input: CategoryInput) -> CmdResult<Category> {
    Ok(state.core()?.store.update_category(&id, &input)?)
}

/// Fails with `conflict` if the category still contains folders.
#[tauri::command(rename_all = "snake_case")]
pub async fn category_delete(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    Ok(state.core()?.store.delete_category(&id)?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn categories_reorder(state: State<'_, AppState>, ids: Vec<String>) -> CmdResult<Vec<Category>> {
    Ok(state.core()?.store.reorder_categories(&ids)?)
}

// ------------------------------------------------------------------------------ folders

/// Checks that a credential fits the provider before anything is saved.
fn check_credential(core: &Core, provider: FolderProvider, credential: Option<&FolderCredential>) -> CmdResult<()> {
    match (credential, provider) {
        (None, _) => Ok(()),
        (Some(FolderCredential::Password { password }), FolderProvider::Webdav) => {
            if password.is_empty() {
                Err(CmdError::invalid("La password non può essere vuota."))
            } else {
                Ok(())
            }
        }
        (Some(FolderCredential::Password { .. }), _) => {
            Err(CmdError::invalid("La password serve solo per le cartelle Nextcloud / WebDAV."))
        }
        (Some(FolderCredential::GdriveFlow { flow_id }), FolderProvider::Gdrive) => {
            core.peek_gdrive(flow_id).map(|_| ())
        }
        (Some(FolderCredential::GdriveFlow { .. }), _) => {
            Err(CmdError::invalid("L'autorizzazione Google serve solo per le cartelle Google Drive."))
        }
    }
}

/// Stores a (pre-checked) credential for a saved folder.
fn apply_credential(core: &Core, folder: &Folder, credential: &FolderCredential) -> CmdResult<()> {
    let secret_ref = folder_secret_ref(&folder.id);
    match credential {
        FolderCredential::Password { password } => {
            core.vault.put(&secret_ref, password)?;
            core.store.set_folder_secret_ref(&folder.id, Some(&secret_ref))?;
        }
        FolderCredential::GdriveFlow { flow_id } => {
            let auth = core.peek_gdrive(flow_id)?;
            core.vault.put(&secret_ref, &auth.secret)?;
            core.store.set_folder_secret_ref(&folder.id, Some(&secret_ref))?;
            if let FolderConfig::Gdrive(cfg) = &folder.config
                && auth.account_email.is_some()
                && cfg.account_email != auth.account_email
            {
                let mut cfg = cfg.clone();
                cfg.account_email = auth.account_email.clone();
                core.store.set_folder_config(&folder.id, &FolderConfig::Gdrive(cfg))?;
            }
            core.forget_gdrive(flow_id);
        }
    }
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub async fn folders_list(state: State<'_, AppState>) -> CmdResult<Vec<Folder>> {
    Ok(state.core()?.store.list_folders()?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn folder_get(state: State<'_, AppState>, id: String) -> CmdResult<Folder> {
    Ok(state.core()?.store.get_folder(&id)?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn folder_create(
    state: State<'_, AppState>,
    input: FolderInput,
    credential: Option<FolderCredential>,
) -> CmdResult<Folder> {
    let core = state.core()?;
    check_credential(&core, input.config.provider(), credential.as_ref())?;
    let folder = core.store.create_folder(&input)?;
    if let Some(c) = &credential
        && let Err(e) = apply_credential(&core, &folder, c)
    {
        if let Err(del) = core.store.delete_folder(&folder.id) {
            tracing::warn!(error = %del, "cannot roll back the folder");
        }
        return Err(e);
    }
    Ok(core.store.get_folder(&folder.id)?)
}

/// `credential` null / absent = keep the stored one. Switching to a local folder drops the
/// stored credential.
#[tauri::command(rename_all = "snake_case")]
pub async fn folder_update(
    state: State<'_, AppState>,
    id: String,
    input: FolderInput,
    credential: Option<FolderCredential>,
) -> CmdResult<Folder> {
    let core = state.core()?;
    check_credential(&core, input.config.provider(), credential.as_ref())?;
    let folder = core.store.update_folder(&id, &input)?;
    if let Some(c) = &credential {
        apply_credential(&core, &folder, c)?;
    } else if folder.provider() == FolderProvider::Local && folder.secret_ref.is_some() {
        core.vault.delete(&folder_secret_ref(&id))?;
        core.store.set_folder_secret_ref(&id, None)?;
    }
    Ok(core.store.get_folder(&id)?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn folder_set_enabled(state: State<'_, AppState>, id: String, enabled: bool) -> CmdResult<Folder> {
    Ok(state.core()?.store.set_folder_enabled(&id, enabled)?)
}

/// Deletes the folder configuration (never the files), its credential and rules.
#[tauri::command(rename_all = "snake_case")]
pub async fn folder_delete(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    Ok(state.core()?.store.delete_folder(&id)?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn folder_test(state: State<'_, AppState>, id: String) -> CmdResult<ConnectionTestResult> {
    let core = state.core()?;
    let folder = core.store.get_folder(&id)?;
    Ok(crate::error::localize_test(core.engine.test_folder(&folder, None).await))
}

fn missing_credential(provider: FolderProvider) -> ConnectionTestResult {
    let message = match provider {
        FolderProvider::Gdrive => "Collega l'account Google per provare la connessione.",
        _ => "Inserisci la password per provare la connessione.",
    };
    ConnectionTestResult {
        ok: false,
        message: message.into(),
        latency_ms: None,
        details: vec![],
        error_code: Some("secret".into()),
    }
}

/// Tests unsaved settings. Without `credential`, uses the stored one of `folder_id`. The test
/// runs on a transient folder, so refreshed tokens are never written over a saved folder.
#[tauri::command(rename_all = "snake_case")]
pub async fn folder_test_settings(
    state: State<'_, AppState>,
    input: FolderInput,
    credential: Option<FolderCredential>,
    folder_id: Option<String>,
) -> CmdResult<ConnectionTestResult> {
    let core = state.core()?;
    let provider = input.config.provider();
    check_credential(&core, provider, credential.as_ref())?;
    let folder = input.to_unsaved_folder();
    let secret: Option<Zeroizing<String>> = match &credential {
        Some(FolderCredential::Password { password }) => Some(Zeroizing::new(password.clone())),
        Some(FolderCredential::GdriveFlow { flow_id }) => Some(Zeroizing::new(core.peek_gdrive(flow_id)?.secret)),
        None => match folder_id.as_deref().filter(|id| !id.is_empty()) {
            Some(id) => {
                let saved = core.store.get_folder(id)?;
                core.vault.get(&saved.secret_ref.unwrap_or_else(|| folder_secret_ref(id)))?
            }
            None => None,
        },
    };
    if secret.is_none() && provider != FolderProvider::Local {
        return Ok(missing_credential(provider));
    }
    Ok(crate::error::localize_test(core.engine.test_folder(&folder, secret.as_deref().map(String::as_str)).await))
}

/// Native directory picker; `null` if cancelled.
#[tauri::command(rename_all = "snake_case")]
pub async fn pick_directory(app: AppHandle, title: Option<String>) -> CmdResult<Option<String>> {
    let title = title.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| "Scegli una cartella".into());
    let path = dialogs::pick_folder(&app, &title).await?;
    Ok(path.map(|p| p.to_string_lossy().into_owned()))
}

// ------------------------------------------------------------------------------ Google OAuth

/// Starts the loopback + PKCE flow and opens the consent page in the system browser.
#[tauri::command(rename_all = "snake_case")]
pub async fn gdrive_oauth_start(
    app: AppHandle,
    state: State<'_, AppState>,
    client_id: String,
    client_secret: String,
) -> CmdResult<GdriveOAuthStart> {
    let core = state.core()?;
    let (client_id, client_secret) = (client_id.trim(), client_secret.trim());
    if client_id.is_empty() || client_secret.is_empty() {
        return Err(CmdError::invalid("Inserisci client ID e client secret del tuo progetto Google."));
    }
    let start = core.oauth.start(client_id, client_secret).await?;
    if let Err(e) = app.opener().open_url(&start.auth_url, None::<&str>) {
        // The UI shows `auth_url` too, so the user can open it by hand.
        tracing::warn!(error = %e, "cannot open the system browser for Google OAuth");
    }
    Ok(start)
}

/// Waits (up to ~5 minutes) for the browser callback. The tokens stay in the backend until a
/// folder create / update / test uses `{type: "gdrive_flow", flow_id}`.
#[tauri::command(rename_all = "snake_case")]
pub async fn gdrive_oauth_complete(state: State<'_, AppState>, flow_id: String) -> CmdResult<GdriveOAuthResult> {
    let core = state.core()?;
    let auth = core.oauth.complete(&flow_id).await.map_err(|e| match e {
        flusso_core::BackendError::Timeout(_) => {
            CmdError::new("timeout", "Autorizzazione Google non completata entro 5 minuti: riprova.")
        }
        flusso_core::BackendError::Other(ref d) if d.contains("cancelled") => {
            CmdError::new("cancelled", "Autorizzazione Google annullata.")
        }
        other => other.into(),
    })?;
    let account_email = auth.account_email.clone();
    core.remember_gdrive(&flow_id, auth);
    Ok(GdriveOAuthResult { flow_id, account_email })
}

#[tauri::command(rename_all = "snake_case")]
pub async fn gdrive_oauth_cancel(state: State<'_, AppState>, flow_id: String) -> CmdResult<()> {
    let core = state.core()?;
    core.oauth.cancel(&flow_id);
    core.forget_gdrive(&flow_id);
    Ok(())
}
