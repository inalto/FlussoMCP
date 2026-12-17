//! Error types of the core crate and the JSON error payload shared with the UI.

use serde::{Deserialize, Serialize};

use crate::backend::BackendError;

/// Result alias used by the store, vault and config modules.
pub type Result<T, E = CoreError> = std::result::Result<T, E>;

/// Why an API key was rejected by [`crate::store::Store::verify_api_key`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthFailure {
    /// Not in the `flusso_` + 40 base62 format.
    Malformed,
    /// Well formed but no key with that hash.
    Unknown,
    Revoked,
    Expired,
}

impl std::fmt::Display for AuthFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Malformed => "malformed API key",
            Self::Unknown => "unknown API key",
            Self::Revoked => "API key revoked",
            Self::Expired => "API key expired",
        })
    }
}

/// Errors of the core crate. Messages never contain secret values.
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("{entity} not found: {id}")]
    NotFound { entity: &'static str, id: String },
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("authentication failed: {0}")]
    Auth(AuthFailure),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("crypto error: {0}")]
    Crypto(String),
    #[error("wrong passphrase or corrupted encrypted data")]
    WrongPassphrase,
    #[error("secrets master key problem: {0}")]
    MasterKey(String),
    #[error("unsupported format: {0}")]
    UnsupportedFormat(String),
    #[error("data directory error: {0}")]
    DataDir(String),
    #[error(transparent)]
    Backend(#[from] BackendError),
}

impl CoreError {
    pub(crate) fn not_found(entity: &'static str, id: impl Into<String>) -> Self {
        Self::NotFound { entity, id: id.into() }
    }

    /// Stable machine readable code (snake_case), used in [`ErrorPayload::code`].
    pub fn code(&self) -> &'static str {
        match self {
            Self::Db(_) => "database",
            Self::NotFound { .. } => "not_found",
            Self::Conflict(_) => "conflict",
            Self::InvalidInput(_) => "invalid_input",
            Self::Auth(_) => "unauthorized",
            Self::Io(_) => "io",
            Self::Json(_) => "invalid_json",
            Self::Crypto(_) => "crypto",
            Self::WrongPassphrase => "wrong_passphrase",
            Self::MasterKey(_) => "master_key",
            Self::UnsupportedFormat(_) => "unsupported_format",
            Self::DataDir(_) => "data_dir",
            Self::Backend(b) => b.code(),
        }
    }
}

/// Error shape returned by every Tauri command (`{ "code": "...", "message": "..." }`).
/// See `ApiError` in `src/lib/api/types.ts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorPayload {
    pub code: String,
    pub message: String,
}

impl ErrorPayload {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self { code: code.into(), message: message.into() }
    }
}

impl From<CoreError> for ErrorPayload {
    fn from(e: CoreError) -> Self {
        Self::new(e.code(), e.to_string())
    }
}

impl From<&CoreError> for ErrorPayload {
    fn from(e: &CoreError) -> Self {
        Self::new(e.code(), e.to_string())
    }
}

impl From<BackendError> for ErrorPayload {
    fn from(e: BackendError) -> Self {
        Self::new(e.code(), e.to_string())
    }
}

impl std::fmt::Display for ErrorPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

impl std::error::Error for ErrorPayload {}
