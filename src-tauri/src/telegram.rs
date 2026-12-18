//! Telegram: construction of the service and the Italian texts of its errors.
//!
//! The lifecycle lives where the engine's does: started in `startup`, stopped in `quit` /
//! `RunEvent::Exit` and while an update is installed (see `lib.rs` and `updater.rs`).

use std::sync::Arc;

use flusso_core::{SecretVault, TelegramApi};
use flusso_engine::Engine;
use flusso_telegram::{Conflict, HttpTelegram, ServiceConfig, ServiceError, TelegramService};

use crate::error::CmdError;

/// Builds the service around the real Bot API client. The same client instance goes to the
/// engine (`telegram_send_message`), so both share one send pacing. Nothing is contacted
/// until `start()` finds a saved token.
pub fn build(engine: &Engine, vault: &SecretVault) -> TelegramService {
    let api: Arc<dyn TelegramApi> = Arc::new(HttpTelegram::new());
    engine.set_telegram(api.clone());
    let cfg = ServiceConfig { app_version: env!("CARGO_PKG_VERSION").to_owned(), ..ServiceConfig::default() };
    TelegramService::new(engine.clone(), vault.clone(), api, cfg)
}

impl From<ServiceError> for CmdError {
    fn from(e: ServiceError) -> Self {
        let code = e.code();
        match e {
            ServiceError::AuthFailed => {
                Self::new(code, "Telegram non accetta questo token: copialo di nuovo per intero da BotFather.")
            }
            ServiceError::Network(_) => {
                Self::new(code, "Telegram non è raggiungibile: controlla la connessione e riprova.")
            }
            ServiceError::Invalid(_) => {
                Self::new(code, "Questo non sembra il token di un bot Telegram: copialo per intero da BotFather.")
            }
            ServiceError::Conflict(reason) => Self::new(
                code,
                match reason {
                    Conflict::Webhook => {
                        "Questo bot è collegato a un altro servizio (webhook). Usa un bot dedicato a FlussoMCP."
                    }
                    Conflict::DifferentBot => {
                        "Il token appartiene a un altro bot. Per cambiare bot scollega prima quello attuale."
                    }
                    Conflict::NotOnline => "Il bot non è in linea: riprova quando è collegato a Telegram.",
                    Conflict::RecentConflict => {
                        "Poco fa un altro programma ha usato questo bot: chi lo usa potrebbe leggere il codice. \
                         Chiudi l'altra installazione o rigenera il token da BotFather, poi riprova tra dieci minuti."
                    }
                    Conflict::TooManyApprovers => {
                        "Hai già il numero massimo di approvatori: rimuovine uno per collegarne un altro."
                    }
                    Conflict::Telegram(_) => {
                        "Un altro programma sta usando questo bot. Se non sei tu, rigenera il token da BotFather."
                    }
                },
            ),
            ServiceError::Core(core) => core.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_keep_their_code_and_never_echo_details() {
        let e: CmdError = ServiceError::AuthFailed.into();
        assert_eq!(e.code(), "auth_failed");
        let e: CmdError = ServiceError::Network("cannot reach Telegram: 10.0.0.1 refused".into()).into();
        assert_eq!(e.code(), "network");
        assert!(!e.message().contains("10.0.0.1"));
        let e: CmdError = ServiceError::Conflict(Conflict::Webhook).into();
        assert_eq!(e.code(), "conflict");
        assert!(e.message().contains("webhook"));
        let e: CmdError = ServiceError::Invalid("x".into()).into();
        assert_eq!(e.code(), "invalid_input");
    }
}
