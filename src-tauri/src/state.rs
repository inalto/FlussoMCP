//! Shared application state managed by Tauri.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use flusso_core::{DataPaths, SecretVault, Store};
use flusso_engine::Engine;
use flusso_files::{GdriveAuthorized, OAuthFlows};
use flusso_telegram::TelegramService;

use crate::error::{CmdError, CmdResult};

/// How long a completed Google authorization is kept in memory waiting for the folder to be
/// saved (the form may stay open for a while).
const GDRIVE_AUTH_TTL: Duration = Duration::from_secs(60 * 60);

/// Everything the commands need once startup succeeded.
pub struct Core {
    pub paths: DataPaths,
    pub store: Store,
    pub vault: SecretVault,
    pub engine: Engine,
    /// The Telegram bot: approvals from the phone and the chats exposed to the AI.
    pub telegram: TelegramService,
    pub oauth: OAuthFlows,
    /// Google authorizations completed by `gdrive_oauth_complete`, keyed by flow id, until a
    /// folder create / update / test consumes them. Tokens never reach the UI.
    gdrive_authorized: Mutex<HashMap<String, (Instant, GdriveAuthorized)>>,
}

impl Core {
    pub fn new(paths: DataPaths, store: Store, vault: SecretVault, engine: Engine) -> Self {
        let telegram = crate::telegram::build(&engine, &vault);
        Self {
            paths,
            store,
            vault,
            engine,
            telegram,
            oauth: OAuthFlows::new(),
            gdrive_authorized: Mutex::new(HashMap::new()),
        }
    }

    fn gdrive_map(&self) -> MutexGuard<'_, HashMap<String, (Instant, GdriveAuthorized)>> {
        let mut map = self.gdrive_authorized.lock().unwrap_or_else(|p| p.into_inner());
        map.retain(|_, (at, _)| at.elapsed() < GDRIVE_AUTH_TTL);
        map
    }

    pub fn remember_gdrive(&self, flow_id: &str, auth: GdriveAuthorized) {
        self.gdrive_map().insert(flow_id.to_owned(), (Instant::now(), auth));
    }

    /// The completed authorization of a flow (still kept for later use).
    pub fn peek_gdrive(&self, flow_id: &str) -> CmdResult<GdriveAuthorized> {
        self.gdrive_map().get(flow_id).map(|(_, a)| a.clone()).ok_or_else(|| {
            CmdError::invalid(
                "L'autorizzazione Google non è stata trovata o è scaduta: collega di nuovo l'account Google.",
            )
        })
    }

    pub fn forget_gdrive(&self, flow_id: &str) {
        self.gdrive_map().remove(flow_id);
    }
}

/// Tauri-managed state: the core, or the reason startup failed (every command then returns
/// that error, while a native dialog explains what to do).
pub struct AppState {
    core: Result<Arc<Core>, CmdError>,
}

impl AppState {
    pub fn ready_arc(core: Arc<Core>) -> Self {
        Self { core: Ok(core) }
    }

    pub fn failed(error: CmdError) -> Self {
        Self { core: Err(error) }
    }

    pub fn core(&self) -> CmdResult<Arc<Core>> {
        self.core.clone()
    }

    pub fn try_core(&self) -> Option<Arc<Core>> {
        self.core.as_ref().ok().cloned()
    }
}
