//! Errors of a tool call, as reported to the AI (`isError` results) and mapped back to
//! [`CoreError`] for the desktop commands.

use flusso_core::{BackendError, CoreError};

/// Why a tool call (or a step of the approval flow) failed. Messages are written for the AI
/// model (English) and never contain secret values.
#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    /// Bad or inconsistent arguments.
    #[error("{0}")]
    Invalid(String),
    /// The key, the tool policy or the resource does not allow it.
    #[error("{0}")]
    Denied(String),
    /// A resource or action does not exist or is not visible to the key.
    #[error("{0}")]
    NotFound(String),
    /// The MCP server is paused by the user.
    #[error("FlussoMCP is paused by the user: tool calls are temporarily refused. Try again later.")]
    Paused,
    #[error("{0}")]
    Backend(BackendError),
    #[error("internal error: {0}")]
    Core(CoreError),
}

impl ToolError {
    pub fn invalid(msg: impl Into<String>) -> Self {
        Self::Invalid(msg.into())
    }
    pub fn denied(msg: impl Into<String>) -> Self {
        Self::Denied(msg.into())
    }
    pub fn not_found(msg: impl Into<String>) -> Self {
        Self::NotFound(msg.into())
    }

    /// Stable snake_case code.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Invalid(_) => "invalid_input",
            Self::Denied(_) => "permission_denied",
            Self::NotFound(_) => "not_found",
            Self::Paused => "paused",
            Self::Backend(b) => b.code(),
            Self::Core(c) => c.code(),
        }
    }

    /// Conversion for desktop commands (`Result<T, CoreError>`).
    pub fn into_core(self) -> CoreError {
        match self {
            Self::Invalid(m) => CoreError::InvalidInput(m),
            Self::Denied(m) => CoreError::Backend(BackendError::PermissionDenied(m)),
            Self::NotFound(m) => CoreError::Backend(BackendError::NotFound(m)),
            Self::Paused => CoreError::Conflict("the server is paused".into()),
            Self::Backend(b) => CoreError::Backend(b),
            Self::Core(c) => c,
        }
    }
}

impl From<CoreError> for ToolError {
    fn from(e: CoreError) -> Self {
        match e {
            CoreError::Backend(b) => Self::Backend(b),
            CoreError::InvalidInput(m) => Self::Invalid(m),
            other => Self::Core(other),
        }
    }
}

impl From<BackendError> for ToolError {
    fn from(e: BackendError) -> Self {
        Self::Backend(e)
    }
}
