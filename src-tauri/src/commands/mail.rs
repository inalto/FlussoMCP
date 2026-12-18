//! Email accounts. Passwords go straight into the vault and are never returned to the UI.

use flusso_core::models::{ConnectionTestResult, MailAccount, MailAccountInput, mail_secret_ref};
use tauri::State;

use crate::error::CmdResult;
use crate::state::{AppState, Core};

/// A non-blank password, if given (null / absent / blank = keep the stored one).
fn given(password: Option<String>) -> Option<String> {
    password.filter(|p| !p.trim().is_empty())
}

fn store_password(core: &Core, id: &str, password: &str) -> CmdResult<()> {
    let secret_ref = mail_secret_ref(id);
    core.vault.put(&secret_ref, password)?;
    core.store.set_mail_account_secret_ref(id, Some(&secret_ref))?;
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub async fn mail_accounts_list(state: State<'_, AppState>) -> CmdResult<Vec<MailAccount>> {
    Ok(state.core()?.store.list_mail_accounts()?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn mail_account_get(state: State<'_, AppState>, id: String) -> CmdResult<MailAccount> {
    Ok(state.core()?.store.get_mail_account(&id)?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn mail_account_create(
    state: State<'_, AppState>,
    input: MailAccountInput,
    password: Option<String>,
) -> CmdResult<MailAccount> {
    let core = state.core()?;
    let account = core.store.create_mail_account(&input)?;
    if let Some(pw) = given(password)
        && let Err(e) = store_password(&core, &account.id, &pw)
    {
        // Do not leave a half-created account behind.
        if let Err(del) = core.store.delete_mail_account(&account.id) {
            tracing::warn!(error = %del, "cannot roll back the mail account");
        }
        return Err(e);
    }
    Ok(core.store.get_mail_account(&account.id)?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn mail_account_update(
    state: State<'_, AppState>,
    id: String,
    input: MailAccountInput,
    password: Option<String>,
) -> CmdResult<MailAccount> {
    let core = state.core()?;
    core.store.update_mail_account(&id, &input)?;
    if let Some(pw) = given(password) {
        store_password(&core, &id, &pw)?;
    }
    Ok(core.store.get_mail_account(&id)?)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn mail_account_set_enabled(state: State<'_, AppState>, id: String, enabled: bool) -> CmdResult<MailAccount> {
    Ok(state.core()?.store.set_mail_account_enabled(&id, enabled)?)
}

/// Deletes the account, its password and the rules scoped to it.
#[tauri::command(rename_all = "snake_case")]
pub async fn mail_account_delete(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    Ok(state.core()?.store.delete_mail_account(&id)?)
}

/// Tests a saved account with its stored password (records `last_check_*`).
#[tauri::command(rename_all = "snake_case")]
pub async fn mail_account_test(state: State<'_, AppState>, id: String) -> CmdResult<ConnectionTestResult> {
    let core = state.core()?;
    let account = core.store.get_mail_account(&id)?;
    Ok(crate::error::localize_test(core.engine.test_mail_account(&account, None).await))
}

/// Tests unsaved settings (wizard). Without `password`, the stored password of `account_id`
/// is used; the saved account's `last_check_*` is not touched by a test of unsaved settings.
#[tauri::command(rename_all = "snake_case")]
pub async fn mail_account_test_settings(
    state: State<'_, AppState>,
    input: MailAccountInput,
    password: Option<String>,
    account_id: Option<String>,
) -> CmdResult<ConnectionTestResult> {
    let core = state.core()?;
    let account = input.to_unsaved_account();
    let secret = match given(password) {
        Some(pw) => Some(flusso_core::Zeroizing::new(pw)),
        None => match account_id.as_deref().filter(|id| !id.is_empty()) {
            Some(id) => {
                let saved = core.store.get_mail_account(id)?;
                let secret_ref = saved.secret_ref.unwrap_or_else(|| mail_secret_ref(id));
                core.vault.get(&secret_ref)?
            }
            None => None,
        },
    };
    let Some(secret) = secret else {
        return Ok(ConnectionTestResult {
            ok: false,
            message: "Inserisci la password per provare la connessione.".into(),
            latency_ms: None,
            details: vec![],
            error_code: Some("secret".into()),
        });
    };
    Ok(crate::error::localize_test(core.engine.test_mail_account(&account, Some(secret.as_str())).await))
}

#[cfg(test)]
mod tests {
    #[test]
    fn blank_password_means_keep() {
        assert_eq!(super::given(None), None);
        assert_eq!(super::given(Some("   ".into())), None);
        assert_eq!(super::given(Some("pw".into())).as_deref(), Some("pw"));
    }
}
