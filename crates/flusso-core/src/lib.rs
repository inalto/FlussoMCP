//! # flusso-core
//!
//! Foundation of FlussoMCP shared by every other crate (see `docs/DESIGN.md` and
//! `docs/CONTRACTS.md`):
//!
//! - [`models`]: data model and UI DTOs (snake_case JSON, mirrored in `src/lib/api/types.ts`);
//! - [`store`]: the SQLite [`Store`] (migrations, seed data, CRUD and queue transitions);
//! - [`secrets`]: the [`SecretVault`] (XChaCha20-Poly1305, master key in the OS keychain or file);
//! - [`config`]: export / import of the configuration, backups and restore;
//! - [`backend`]: [`MailBackend`] / [`StorageBackend`] traits and their types;
//! - [`telegram`]: the [`TelegramApi`] trait and its wire types (the HTTP client lives in `flusso-telegram`);
//! - [`events`]: [`AppEvent`] and the broadcast [`EventBus`];
//! - [`paths`]: data directory layout ([`DataPaths`]).

pub mod backend;
pub mod config;
pub mod error;
pub mod events;
pub mod models;
pub mod paths;
pub mod secrets;
pub mod store;
pub mod telegram;
pub mod util;

pub use backend::{BackendError, BackendResult, MailBackend, SecretSink, StorageBackend, StorageCtx};
pub use error::{AuthFailure, CoreError, ErrorPayload, Result};
pub use events::{AppEvent, EventBus};
pub use paths::DataPaths;
pub use secrets::{SecretVault, VaultSecretSink};
pub use store::Store;
pub use telegram::{TelegramApi, TgError, TgResult};
pub use util::{Timestamp, new_id, now};
pub use zeroize::Zeroizing;

/// Version of the core crate (same as the workspace version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
