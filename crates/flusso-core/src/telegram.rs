//! Telegram Bot API client trait and its wire types (DESIGN.md section 11.3).
//!
//! Like [`crate::backend::MailBackend`], the client is stateless about credentials: the bot
//! token is read from the vault by the caller and passed to every call, never kept by the
//! client. The real implementation (`flusso_telegram::HttpTelegram`) lives outside the core so
//! that no HTTP stack enters this crate; tests use an in-memory fake and never the real API.

use async_trait::async_trait;

use crate::models::{TelegramBot, TelegramChatKind};
use crate::util::Timestamp;

pub use crate::models::TELEGRAM_SECRET_REF;

/// Longest text of a message accepted by `sendMessage` / `editMessageText`, measured with
/// [`tg_text_len`].
pub const TG_MAX_TEXT_CHARS: usize = 4096;

/// Length of a text the way Telegram counts it: UTF-16 code units, so a character outside the
/// Basic Multilingual Plane (most emoji) counts as two. Counting Unicode scalars instead would
/// let through a text that Telegram refuses only after the user has approved it.
pub fn tg_text_len(text: &str) -> usize {
    text.encode_utf16().count()
}
/// Longest text of `answerCallbackQuery`.
pub const TG_MAX_CALLBACK_ANSWER_CHARS: usize = 200;

pub type TgResult<T> = std::result::Result<T, TgError>;

/// Errors of a Bot API call. Messages never contain the token nor the request URL.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TgError {
    /// 401: the token is wrong or was revoked.
    #[error("Telegram rejected the bot token")]
    Unauthorized,
    /// 409: another consumer is polling the bot, or a webhook is set.
    #[error("Telegram reported a conflict: {0}")]
    Conflict(String),
    /// 429: wait this many seconds.
    #[error("Telegram asked to slow down: retry in {0} s")]
    RetryAfter(u32),
    /// 403: the bot was blocked by the user or removed from the chat.
    #[error("Telegram refused the request: {0}")]
    Forbidden(String),
    /// 400: e.g. message not found, message is not modified, chat not found.
    #[error("Telegram rejected the request: {0}")]
    BadRequest(String),
    #[error("cannot reach Telegram: {0}")]
    Network(String),
    #[error("Telegram did not answer in time")]
    Timeout,
    #[error("Telegram server error (HTTP {0})")]
    Server(u16),
    #[error("unexpected answer from Telegram: {0}")]
    Protocol(String),
}

impl TgError {
    /// Transient problems worth a retry with backoff.
    pub fn is_transient(&self) -> bool {
        matches!(self, Self::Network(_) | Self::Timeout | Self::Server(_) | Self::RetryAfter(_))
    }
}

/// `getMe`: the same shape the app shows and stores.
pub type TgBot = TelegramBot;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TgWebhookInfo {
    /// Empty when no webhook is set.
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TgUser {
    pub id: i64,
    pub is_bot: bool,
    /// First and last name.
    pub name: String,
    pub username: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TgChat {
    pub id: i64,
    pub kind: TelegramChatKind,
    /// Title of the group or channel; the user's name for private chats.
    pub title: String,
    pub username: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TgMessage {
    pub message_id: i64,
    pub date: Timestamp,
    pub chat: TgChat,
    /// Missing for channel posts.
    pub from: Option<TgUser>,
    /// Text, or the caption of a media message.
    pub text: Option<String>,
    /// Photo, document, audio, video, voice, sticker and the like.
    pub has_media: bool,
    pub reply_to_message_id: Option<i64>,
    /// The group became a supergroup with this new chat id.
    pub migrate_to_chat_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TgCallback {
    pub id: String,
    pub from: TgUser,
    /// Chat and message carrying the pressed button (`None` for inaccessible messages).
    pub message: Option<TgCallbackMessage>,
    pub data: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TgCallbackMessage {
    pub chat: TgChat,
    pub message_id: i64,
}

/// The bot's own membership in a chat changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TgChatMember {
    pub chat: TgChat,
    pub from: TgUser,
    /// `false` when the bot was removed, left or was blocked (`left`, `kicked`).
    pub present: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TgUpdateKind {
    Message(TgMessage),
    ChannelPost(TgMessage),
    Callback(TgCallback),
    MyChatMember(TgChatMember),
    /// Anything else (edits, polls, ...): acknowledged and ignored.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TgUpdate {
    pub update_id: i64,
    pub kind: TgUpdateKind,
}

/// One inline keyboard button: `data` is the `callback_data` (1-64 bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TgButton {
    pub text: String,
    pub data: String,
}

pub type TgKeyboard = Vec<Vec<TgButton>>;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TgOutgoing {
    pub chat_id: i64,
    pub text: String,
    /// `parse_mode = HTML` (dynamic text must be escaped by the caller); `false` = plain text.
    pub html: bool,
    pub keyboard: Option<TgKeyboard>,
    /// `protect_content`: the message cannot be forwarded or saved.
    pub protect: bool,
    /// `disable_notification`.
    pub silent: bool,
    pub reply_to: Option<i64>,
}

/// `editMessageText`. `keyboard: None` removes the buttons.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TgEdit {
    pub chat_id: i64,
    pub message_id: i64,
    pub text: String,
    pub html: bool,
    pub keyboard: Option<TgKeyboard>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TgSent {
    pub message_id: i64,
    pub date: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TgCommand {
    pub command: String,
    pub description: String,
}

/// The subset of the Bot API FlussoMCP uses. Link previews are always disabled.
#[async_trait]
pub trait TelegramApi: Send + Sync + 'static {
    async fn get_me(&self, token: &str) -> TgResult<TgBot>;
    async fn get_webhook_info(&self, token: &str) -> TgResult<TgWebhookInfo>;
    /// Long poll (`timeout_secs = 0` returns at once). Only messages, channel posts, callback
    /// queries and the bot's own membership changes are requested.
    async fn get_updates(&self, token: &str, offset: Option<i64>, timeout_secs: u32) -> TgResult<Vec<TgUpdate>>;
    async fn send_message(&self, token: &str, msg: &TgOutgoing) -> TgResult<TgSent>;
    async fn edit_message(&self, token: &str, edit: &TgEdit) -> TgResult<()>;
    async fn answer_callback(&self, token: &str, query_id: &str, text: &str, alert: bool) -> TgResult<()>;
    /// Commands shown in private chats (best effort).
    async fn set_commands(&self, token: &str, commands: &[TgCommand]) -> TgResult<()>;
}

/// Escapes dynamic text for `parse_mode = HTML`.
pub fn html_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            c => out.push(c),
        }
    }
    out
}

/// Cleans a name or title written by a third party before it is stored or shown: control
/// characters (and the Unicode direction overrides) removed, whitespace collapsed, at most 64
/// characters.
pub fn clean_label(s: &str) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in s.chars() {
        let hidden =
            c.is_control() || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
        if hidden || c.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(c);
    }
    if out.chars().count() > 64 {
        out = out.chars().take(63).collect::<String>() + "…";
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaping_and_labels() {
        assert_eq!(html_escape("a<b> & c"), "a&lt;b&gt; &amp; c");
        assert_eq!(clean_label("  Mario\n\tRossi\u{202E}  "), "Mario Rossi");
        assert_eq!(clean_label(&"x".repeat(200)).chars().count(), 64);
        assert_eq!(clean_label("\u{0007}"), "");
    }

    #[test]
    fn errors_are_transient_or_not() {
        assert!(TgError::Timeout.is_transient());
        assert!(TgError::Server(502).is_transient());
        assert!(!TgError::Unauthorized.is_transient());
        assert!(!TgError::BadRequest("x".into()).is_transient());
    }
}
