//! Errors returned by Tauri commands.
//!
//! Every command returns `Result<T, CmdError>`. `CmdError` serializes exactly like
//! [`flusso_core::ErrorPayload`] (`{ "code": "...", "message": "..." }`, `ApiError` in
//! `src/lib/api/types.ts`), but its `From` conversions produce **Italian** messages for the
//! UI, keeping the stable machine `code` of the core/backends untouched.

use flusso_core::models::{ConnectionTestResult, ServerInfo, ServerStatus};
use flusso_core::{BackendError, CoreError, ErrorPayload};
use serde::Serialize;

/// Error of a Tauri command: `{ code, message }` with an Italian, user-facing message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct CmdError(pub ErrorPayload);

pub type CmdResult<T> = std::result::Result<T, CmdError>;

impl CmdError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self(ErrorPayload::new(code, message))
    }

    /// Unexpected failure inside the shell (`internal`).
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new("internal", message)
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new("invalid_input", message)
    }

    pub fn code(&self) -> &str {
        &self.0.code
    }

    pub fn message(&self) -> &str {
        &self.0.message
    }
}

impl std::fmt::Display for CmdError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.0.message, self.0.code)
    }
}

impl std::error::Error for CmdError {}

impl From<CoreError> for CmdError {
    fn from(e: CoreError) -> Self {
        Self::new(e.code(), core_message(&e))
    }
}

impl From<BackendError> for CmdError {
    fn from(e: BackendError) -> Self {
        Self::new(e.code(), backend_message(&e))
    }
}

impl From<ErrorPayload> for CmdError {
    fn from(e: ErrorPayload) -> Self {
        Self(e)
    }
}

impl From<tauri::Error> for CmdError {
    fn from(e: tauri::Error) -> Self {
        Self::internal(format!("Errore interno dell'app: {e}"))
    }
}

impl From<tokio::task::JoinError> for CmdError {
    fn from(e: tokio::task::JoinError) -> Self {
        Self::internal(format!("Operazione interrotta: {e}"))
    }
}

fn entity_it(entity: &str) -> &'static str {
    match entity {
        "action" => "Azione",
        "activity" => "Voce di attività",
        "auto rule" => "Regola automatica",
        "backup" => "Backup",
        "category" => "Categoria",
        "folder" => "Cartella",
        "guideline" => "Linea guida",
        "mail account" => "Account email",
        "tag" => "Tag",
        "telegram approver" => "Approvatore Telegram",
        "telegram chat" => "Chat Telegram",
        "telegram message" => "Messaggio Telegram",
        "telegram notice" | "telegram notice item" => "Messaggio di approvazione",
        "tool" => "Strumento",
        "api key" | "api_key" | "API key" => "Chiave API",
        _ => "Elemento",
    }
}

/// Known English details from core/engine translated to Italian. Unknown details are kept
/// as they are after an Italian lead-in, so nothing useful is lost.
fn translate_detail(detail: &str) -> Option<String> {
    const EXACT: &[(&str, &str)] = &[
        ("the server is paused", "Il server MCP è in pausa."),
        (
            flusso_engine::APPROVALS_HELD,
            "È in corso l'installazione di un aggiornamento: le approvazioni sono sospese fino al riavvio dell'app.",
        ),
        ("the action has expired and can no longer be approved", "L'azione è scaduta e non può più essere approvata."),
        (
            "the API key that requested this action no longer exists",
            "La chiave API che ha chiesto questa azione non esiste più.",
        ),
        ("builtin tags cannot be deleted", "I tag predefiniti non si possono eliminare."),
        ("the vault is needed to export secrets", "Serve l'archivio dei segreti per esportare le password."),
        ("the passphrase must be at least 8 characters", "La passphrase deve avere almeno 8 caratteri."),
        (
            "the approval policy applies only to executive tools",
            "La politica di approvazione vale solo per gli strumenti esecutivi.",
        ),
        ("tag name must not contain spaces or commas", "Il nome del tag non può contenere spazi o virgole."),
        ("tag name is too long (max 40)", "Il nome del tag è troppo lungo (massimo 40 caratteri)."),
        ("system tools cannot be disabled", "Gli strumenti di sistema non si possono disattivare."),
        (
            "server URL must start with https:// or http://",
            "L'indirizzo del server deve iniziare con https:// o http://.",
        ),
        ("resource_id requires resource_kind", "Una risorsa specifica richiede anche il tipo di risorsa."),
        ("ports must be between 1 and 65535", "Le porte devono essere comprese tra 1 e 65535."),
        ("local folder path must be absolute", "Il percorso della cartella locale deve essere assoluto."),
        ("invalid secret reference", "Riferimento al segreto non valido."),
        ("email address is not valid", "L'indirizzo email non è valido."),
        ("arguments must be a JSON object", "Gli argomenti devono essere un oggetto JSON."),
        (
            "a guideline scoped to tags needs at least one tag",
            "Una linea guida limitata ai tag richiede almeno un tag.",
        ),
    ];
    if let Some((_, it)) = EXACT.iter().find(|(en, _)| *en == detail) {
        return Some((*it).to_owned());
    }
    if let Some(rest) = detail.strip_prefix("the action is no longer pending (status: ") {
        let status = rest.trim_end_matches(')');
        return Some(format!("L'azione non è più in attesa (stato: {}).", status_it(status)));
    }
    if let Some(rest) = detail.strip_prefix("the category still contains ") {
        let n = rest.split_whitespace().next().unwrap_or("?");
        return Some(format!("La categoria contiene ancora {n} cartelle: spostale o eliminale prima."));
    }
    if let Some(what) = detail.strip_suffix(" already exists") {
        return Some(format!("Esiste già un elemento con questo nome ({what})."));
    }
    if detail.starts_with("port ") && detail.contains("already in use") {
        let port = detail.split_whitespace().nth(1).unwrap_or("?");
        return Some(format!("La porta {port} è già usata da un altro programma: scegline un'altra in Impostazioni."));
    }
    if let Some(rest) = detail.strip_prefix("not allowed to listen on ") {
        let addr = rest.split(':').next().unwrap_or(rest);
        return Some(format!("Non è permesso usare questo indirizzo ({addr}): scegli una porta sopra 1024."));
    }
    if let Some(field) = detail.strip_suffix(" must not be empty") {
        return Some(format!("Il campo «{field}» non può essere vuoto."));
    }
    if let Some(id) = detail.strip_prefix("unknown tag id ") {
        return Some(format!("Tag sconosciuto: {id}."));
    }
    if let Some(id) = detail.strip_prefix("unknown category ") {
        return Some(format!("Categoria sconosciuta: {id}."));
    }
    None
}

fn status_it(status: &str) -> &str {
    match status {
        "pending" => "in attesa",
        "approved" => "approvata",
        "executing" => "in esecuzione",
        "done" => "completata",
        "failed" => "fallita",
        "rejected" => "rifiutata",
        "expired" => "scaduta",
        "cancelled" => "annullata",
        other => other,
    }
}

fn with_detail(lead: &str, detail: &str) -> String {
    match translate_detail(detail) {
        Some(it) => it,
        None if detail.trim().is_empty() => format!("{lead}."),
        None => format!("{lead}: {detail}"),
    }
}

/// Italian message for a core error.
pub fn core_message(e: &CoreError) -> String {
    match e {
        CoreError::NotFound { entity, .. } => format!("{} non trovato o già eliminato.", entity_it(entity)),
        CoreError::Conflict(d) => with_detail("Operazione non possibile", d),
        CoreError::InvalidInput(d) => with_detail("Dati non validi", d),
        CoreError::Auth(_) => "Chiave API non valida, revocata o scaduta.".to_owned(),
        CoreError::Db(d) => format!("Errore del database interno: {d}"),
        CoreError::Io(d) => format!("Errore di lettura/scrittura su disco: {d}"),
        CoreError::Json(d) => format!("Il file o i dati JSON non sono validi: {d}"),
        CoreError::Crypto(_) => "Errore di cifratura dei segreti.".to_owned(),
        CoreError::WrongPassphrase => "Passphrase errata oppure file danneggiato.".to_owned(),
        CoreError::MasterKey(d) => format!("Problema con la chiave principale dei segreti: {d}"),
        CoreError::UnsupportedFormat(d) => format!("Formato non supportato: {d}"),
        CoreError::DataDir(d) => format!("Problema con la cartella dei dati: {d}"),
        CoreError::Backend(b) => backend_message(b),
    }
}

/// Italian message for a backend error (mail / storage).
pub fn backend_message(e: &BackendError) -> String {
    match e {
        BackendError::AuthFailed(d) => with_detail("Autenticazione non riuscita", d),
        BackendError::NotFound(d) => with_detail("Non trovato", d),
        BackendError::PermissionDenied(d) => with_detail("Permesso negato", d),
        BackendError::ReadOnly(d) => with_detail("Risorsa in sola lettura", d),
        BackendError::PathEscapesRoot(d) => with_detail("Percorso fuori dalla cartella consentita", d),
        BackendError::AlreadyExists(d) => with_detail("Esiste già", d),
        BackendError::Timeout(d) => with_detail("Tempo scaduto", d),
        BackendError::Network(d) => with_detail("Errore di rete", d),
        BackendError::InvalidInput(d) => with_detail("Dati non validi", d),
        BackendError::TooLarge(d) => with_detail("Troppo grande", d),
        BackendError::Unsupported(d) => with_detail("Operazione non supportata", d),
        BackendError::Protocol(d) => with_detail("Risposta inattesa dal server", d),
        BackendError::Secret(d) => with_detail("Problema con le credenziali salvate", d),
        BackendError::Other(d) => with_detail("Errore", d),
    }
}

/// Rebuilds a backend error from its code and its English `Display` text (the form the engine
/// puts in data fields such as [`ConnectionTestResult::message`]).
fn backend_error_from_display(code: &str, text: &str) -> Option<BackendError> {
    let make: fn(String) -> BackendError = match code {
        "auth_failed" => BackendError::AuthFailed,
        "not_found" => BackendError::NotFound,
        "permission_denied" => BackendError::PermissionDenied,
        "read_only" => BackendError::ReadOnly,
        "path_escapes_root" => BackendError::PathEscapesRoot,
        "already_exists" => BackendError::AlreadyExists,
        "timeout" => BackendError::Timeout,
        "network" => BackendError::Network,
        "invalid_input" => BackendError::InvalidInput,
        "too_large" => BackendError::TooLarge,
        "unsupported" => BackendError::Unsupported,
        "protocol" => BackendError::Protocol,
        "secret" => BackendError::Secret,
        "other" => BackendError::Other,
        _ => return None,
    };
    let prefix = make(String::new()).to_string();
    Some(make(text.strip_prefix(prefix.as_str()).unwrap_or(text).to_owned()))
}

/// Italian message of a failed connection test (successful ones are written in Italian by the
/// backends already).
pub fn localize_test(mut r: ConnectionTestResult) -> ConnectionTestResult {
    if !r.ok
        && let Some(e) = r.error_code.as_deref().and_then(|c| backend_error_from_display(c, &r.message))
    {
        r.message = backend_message(&e);
    }
    r
}

/// Italian text for [`ServerStatus::error`] (an English `CoreError` display from the engine).
pub fn localize_status(mut s: ServerStatus) -> ServerStatus {
    if let Some(err) = s.error.take() {
        let detail =
            ["conflict: ", "I/O error: ", "invalid input: "].iter().find_map(|p| err.strip_prefix(p)).unwrap_or(&err);
        s.error = Some(translate_detail(detail).unwrap_or_else(|| format!("Il server MCP non è partito: {detail}")));
    }
    s
}

pub fn localize_info(mut i: ServerInfo) -> ServerInfo {
    i.status = localize_status(i.status);
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_fields_are_localized() {
        let s = ServerStatus {
            state: flusso_core::models::ServerState::Error,
            paused: false,
            host: "127.0.0.1".into(),
            port: 7411,
            url: String::new(),
            error: Some(
                "conflict: port 7411 is already in use by another program: choose a different port in Settings".into(),
            ),
            started_at: None,
        };
        let s = localize_status(s);
        assert!(s.error.as_deref().unwrap().starts_with("La porta 7411"), "{:?}", s.error);

        let r = ConnectionTestResult {
            ok: false,
            message: BackendError::AuthFailed("IMAP: wrong password".into()).to_string(),
            latency_ms: None,
            details: vec![],
            error_code: Some("auth_failed".into()),
        };
        assert_eq!(localize_test(r).message, "Autenticazione non riuscita: IMAP: wrong password");
    }

    #[test]
    fn serializes_like_error_payload() {
        let e = CmdError::from(CoreError::Conflict("builtin tags cannot be deleted".into()));
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["code"], "conflict");
        assert_eq!(v["message"], "I tag predefiniti non si possono eliminare.");
        assert_eq!(v.as_object().unwrap().len(), 2);
    }

    #[test]
    fn localizes_known_and_unknown_details() {
        let e = CmdError::from(CoreError::Conflict("the action is no longer pending (status: done)".into()));
        assert_eq!(e.message(), "L'azione non è più in attesa (stato: completata).");
        let e = CmdError::from(CoreError::Conflict(flusso_engine::APPROVALS_HELD.into()));
        assert!(e.message().starts_with("È in corso l'installazione di un aggiornamento"), "{}", e.message());
        let e = CmdError::from(CoreError::InvalidInput("something new".into()));
        assert_eq!(e.message(), "Dati non validi: something new");
        assert_eq!(e.code(), "invalid_input");
        let e = CmdError::from(CoreError::NotFound { entity: "folder", id: "x".into() });
        assert_eq!(e.code(), "not_found");
        assert!(e.message().starts_with("Cartella"));
        let e = CmdError::from(CoreError::WrongPassphrase);
        assert_eq!(e.code(), "wrong_passphrase");
        let e = CmdError::from(CoreError::Conflict(
            "port 7411 is already in use by another program: choose a different port in Settings".into(),
        ));
        assert!(e.message().contains("7411"));
    }
}
