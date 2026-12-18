//! Telegram integration of FlussoMCP (DESIGN.md section 11).
//!
//! - [`HttpTelegram`]: the real [`flusso_core::TelegramApi`] over HTTPS (long polling, no
//!   webhook, no public endpoint). The bot token travels in the URL path, so no error and no
//!   log line of this crate ever carries a URL.
//! - [`TelegramService`]: polls the bot, links approvers with a one-time code, keeps the
//!   approval messages in step with the queue, handles button presses and bot commands and
//!   records the messages of the chats the user allowed.
//!
//! The service contains no approval logic of its own: every decision goes through
//! `Engine::approve_as` / `Engine::reject_as`, the same path the desktop app uses.

mod api;
mod link;
mod notify;
mod service;
mod texts;
mod updates;

pub use api::{HttpTelegram, Pacing, TELEGRAM_API_BASE};
pub use link::MAX_SENDER_ATTEMPTS;
pub use link::{LINK_ALPHABET, LINK_CODE_LEN, MAX_LINK_ATTEMPTS, normalize_code, parse_callback};
pub use service::{Conflict, ServiceConfig, ServiceError, ServiceResult, TEST_NOT_DELIVERED, TelegramService};

/// Installs the process-wide rustls crypto provider (ring). Idempotent; the same provider the
/// rest of the app installs.
pub fn install_crypto_provider() {
    // The ring provider is deprecated only because it lacks post-quantum key exchange.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
}
