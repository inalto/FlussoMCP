//! # flusso-engine
//!
//! Tool catalog, approval engine, executor, guidelines composition and the MCP Streamable HTTP
//! server of FlussoMCP (see `docs/DESIGN.md` sections 5 and 6 and `docs/CONTRACTS.md` 3.3).
//!
//! - [`catalog`]: every MCP tool (name, kind, default tags, description, JSON Schema).
//! - [`Engine`]: the facade used by the MCP server and the desktop shell — tool calls with the
//!   approval flow, queue decisions (approve / reject / edit / bulk / rules), auto-approve and
//!   pause switches, guideline previews, connection tests, server lifecycle, housekeeping.
//! - [`server`]: `POST /mcp` (JSON-RPC 2.0, batches), `GET /health`, bearer auth, Origin check.
//!
//! The engine depends only on `flusso-core`: mail and storage arrive as
//! `Arc<dyn MailBackend>` / `Arc<dyn StorageBackend>`, the Telegram client as
//! `Arc<dyn TelegramApi>` through [`Engine::set_telegram`].

pub mod access;
pub mod args;
pub mod catalog;
pub mod describe;
mod engine;
pub mod error;
mod exec;
pub mod guidelines;
pub mod preview;
pub mod server;

pub use access::{Availability, CallContext, ToolView};
pub use engine::{
    ACTIVITY_RETENTION_DAYS, APPROVALS_HELD, CallError, Engine, HOUSEKEEPING_INTERVAL, TELEGRAM_MAX_MESSAGES_PER_CHAT,
    TELEGRAM_NOTICE_RETENTION_DAYS, ToolResult, action_status_json, decide,
};
pub use error::ToolError;
pub use server::{ServerHandle, serve};

/// Version reported by `serverInfo` and `/health`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
