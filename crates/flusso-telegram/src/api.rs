//! `HttpTelegram`: the Bot API over HTTPS (DESIGN.md section 11.3).
//!
//! **The bot token is part of the URL path.** Therefore: every `reqwest` error goes through
//! `without_url()`, no URL is ever logged, and the texts Telegram returns are scrubbed of the
//! token before they enter a [`TgError`].

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use chrono::TimeZone;
use flusso_core::Timestamp;
use flusso_core::models::{TelegramBot, TelegramChatKind};
use flusso_core::telegram::{
    TelegramApi, TgCallback, TgCallbackMessage, TgChat, TgChatMember, TgCommand, TgEdit, TgError, TgKeyboard,
    TgMessage, TgOutgoing, TgResult, TgSent, TgUpdate, TgUpdateKind, TgUser, TgWebhookInfo,
};
use reqwest::{Client, redirect};
use serde_json::{Value, json};
use tokio::time::Instant;

pub const TELEGRAM_API_BASE: &str = "https://api.telegram.org";

const USER_AGENT: &str = concat!("FlussoMCP/", env!("CARGO_PKG_VERSION"));
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const CALL_TIMEOUT: Duration = Duration::from_secs(15);
/// Added to the long poll timeout to get the HTTP timeout of `getUpdates`.
const POLL_MARGIN: Duration = Duration::from_secs(10);
const UPDATES_LIMIT: u32 = 100;
const ALLOWED_UPDATES: [&str; 4] = ["message", "channel_post", "callback_query", "my_chat_member"];
/// A 429 asking to wait at most this long is waited for and retried once.
const MAX_RETRY_AFTER_SECS: u32 = 30;
const MAX_ERROR_CHARS: usize = 200;

/// Send pacing, shared by the service and the engine because both use the same client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pacing {
    /// Minimum distance between two messages (or edits) in the same chat.
    pub per_chat: Duration,
    /// Messages per minute in one group (negative chat id).
    pub group_per_minute: usize,
    /// Messages per second overall.
    pub global_per_second: usize,
}

impl Default for Pacing {
    fn default() -> Self {
        Self { per_chat: Duration::from_millis(1100), group_per_minute: 20, global_per_second: 20 }
    }
}

#[derive(Default)]
struct PacerState {
    last_in_chat: HashMap<i64, Instant>,
    group_window: HashMap<i64, VecDeque<Instant>>,
    global: VecDeque<Instant>,
}

struct Pacer {
    pacing: Pacing,
    state: Mutex<PacerState>,
}

impl Pacer {
    /// Reserves the next free slot for `chat_id` and returns when it starts.
    fn reserve(&self, chat_id: i64) -> Instant {
        let p = self.pacing;
        let now = Instant::now();
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut at = now;
        if let Some(last) = s.last_in_chat.get(&chat_id) {
            at = at.max(*last + p.per_chat);
        }
        if chat_id < 0 && p.group_per_minute > 0 {
            let w = s.group_window.entry(chat_id).or_default();
            if w.len() >= p.group_per_minute {
                at = at.max(w[w.len() - p.group_per_minute] + Duration::from_secs(60));
            }
        }
        if p.global_per_second > 0 && s.global.len() >= p.global_per_second {
            at = at.max(s.global[s.global.len() - p.global_per_second] + Duration::from_secs(1));
        }
        s.last_in_chat.insert(chat_id, at);
        if chat_id < 0 {
            let w = s.group_window.entry(chat_id).or_default();
            w.push_back(at);
            while w.len() > p.group_per_minute.max(1) {
                w.pop_front();
            }
        }
        s.global.push_back(at);
        while s.global.len() > p.global_per_second.max(1) {
            s.global.pop_front();
        }
        if s.last_in_chat.len() > 2000 {
            let old = now.checked_sub(Duration::from_secs(120));
            s.last_in_chat.retain(|_, t| old.is_none_or(|o| *t > o));
            s.group_window.retain(|_, w| w.back().is_some_and(|t| old.is_none_or(|o| *t > o)));
        }
        at
    }

    async fn wait(&self, chat_id: i64) {
        let at = self.reserve(chat_id);
        tokio::time::sleep_until(at).await;
    }
}

/// The real Telegram client. It keeps no token: every call receives it.
pub struct HttpTelegram {
    base: String,
    client: OnceLock<Result<Client, String>>,
    pacer: Pacer,
}

impl std::fmt::Debug for HttpTelegram {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpTelegram").finish_non_exhaustive()
    }
}

impl Default for HttpTelegram {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpTelegram {
    pub fn new() -> Self {
        Self::with_base_url(TELEGRAM_API_BASE)
    }

    /// For tests against a local fake server.
    pub fn with_base_url(base: impl Into<String>) -> Self {
        Self {
            base: base.into().trim_end_matches('/').to_owned(),
            client: OnceLock::new(),
            pacer: Pacer { pacing: Pacing::default(), state: Mutex::new(PacerState::default()) },
        }
    }

    pub fn with_pacing(mut self, pacing: Pacing) -> Self {
        self.pacer.pacing = pacing;
        self
    }

    fn client(&self) -> TgResult<&Client> {
        self.client
            .get_or_init(|| {
                crate::install_crypto_provider();
                Client::builder()
                    .user_agent(USER_AGENT)
                    .connect_timeout(CONNECT_TIMEOUT)
                    .timeout(CALL_TIMEOUT)
                    .redirect(redirect::Policy::none())
                    .build()
                    .map_err(|e| format!("cannot initialise the HTTP client: {}", e.without_url()))
            })
            .as_ref()
            .map_err(|e| TgError::Network(e.clone()))
    }

    /// One Bot API call. Returns the `result` member of a successful answer.
    async fn call(&self, token: &str, method: &str, body: &Value, timeout: Duration) -> TgResult<Value> {
        // The URL contains the token: it must never reach an error or a log line.
        let url = format!("{}/bot{}/{}", self.base, token, method);
        let resp =
            self.client()?.post(url).timeout(timeout).json(body).send().await.map_err(|e| transport_error(e, token))?;
        let status = resp.status().as_u16();
        let bytes = resp.bytes().await.map_err(|e| transport_error(e, token))?;
        let Ok(envelope) = serde_json::from_slice::<Value>(&bytes) else {
            return Err(match status {
                500..=599 => TgError::Server(status),
                401 | 404 => TgError::Unauthorized,
                _ => TgError::Protocol(format!("HTTP {status} without a JSON body")),
            });
        };
        if envelope.get("ok").and_then(Value::as_bool) == Some(true) {
            return Ok(envelope.get("result").cloned().unwrap_or(Value::Null));
        }
        let code = envelope.get("error_code").and_then(Value::as_u64).map(|c| c as u16).unwrap_or(status);
        let description = scrub(envelope.get("description").and_then(Value::as_str).unwrap_or("no description"), token);
        Err(match code {
            // A token with a wrong shape is answered with 404 "Not Found".
            401 | 404 => TgError::Unauthorized,
            409 => TgError::Conflict(description),
            429 => {
                let wait = envelope.pointer("/parameters/retry_after").and_then(Value::as_u64).unwrap_or(1);
                TgError::RetryAfter(u32::try_from(wait).unwrap_or(u32::MAX))
            }
            403 => TgError::Forbidden(description),
            400 => TgError::BadRequest(description),
            500..=599 => TgError::Server(code),
            _ => TgError::Protocol(format!("HTTP {code}: {description}")),
        })
    }

    /// A call that writes into a chat: paced, and retried once after a short 429.
    async fn paced(&self, token: &str, chat_id: i64, method: &str, body: &Value) -> TgResult<Value> {
        self.pacer.wait(chat_id).await;
        match self.call(token, method, body, CALL_TIMEOUT).await {
            Err(TgError::RetryAfter(secs)) if secs <= MAX_RETRY_AFTER_SECS => {
                tokio::time::sleep(Duration::from_secs(u64::from(secs))).await;
                self.pacer.wait(chat_id).await;
                self.call(token, method, body, CALL_TIMEOUT).await
            }
            other => other,
        }
    }
}

/// Maps a transport error without its URL (which contains the token).
fn transport_error(e: reqwest::Error, token: &str) -> TgError {
    let e = e.without_url();
    if e.is_timeout() {
        return TgError::Timeout;
    }
    let what = if e.is_connect() {
        "connection failed".to_owned()
    } else if e.is_decode() || e.is_body() {
        "the answer could not be read".to_owned()
    } else {
        scrub(&e.to_string(), token)
    };
    TgError::Network(what)
}

/// Removes the token from a text that comes from outside and caps its length.
fn scrub(text: &str, token: &str) -> String {
    let mut out = if token.is_empty() { text.to_owned() } else { text.replace(token, "<token>") };
    if let Some((id, secret)) = token.split_once(':')
        && !secret.is_empty()
    {
        out = out.replace(secret, "<token>");
        let _ = id;
    }
    if out.chars().count() > MAX_ERROR_CHARS {
        out = out.chars().take(MAX_ERROR_CHARS - 1).collect::<String>() + "…";
    }
    out
}

fn keyboard_json(keyboard: Option<&TgKeyboard>) -> Value {
    let rows: Vec<Vec<Value>> = keyboard
        .map(|k| {
            k.iter()
                .map(|row| row.iter().map(|b| json!({ "text": b.text, "callback_data": b.data })).collect())
                .collect()
        })
        .unwrap_or_default();
    json!({ "inline_keyboard": rows })
}

fn timestamp(secs: i64) -> Timestamp {
    chrono::Utc.timestamp_opt(secs, 0).single().unwrap_or_else(flusso_core::now)
}

fn text_of(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn full_name(v: &Value) -> String {
    let first = v.get("first_name").and_then(Value::as_str).unwrap_or_default();
    let last = v.get("last_name").and_then(Value::as_str).unwrap_or_default();
    format!("{first} {last}").trim().to_owned()
}

fn parse_user(v: &Value) -> Option<TgUser> {
    Some(TgUser {
        id: v.get("id")?.as_i64()?,
        is_bot: v.get("is_bot").and_then(Value::as_bool).unwrap_or(false),
        name: full_name(v),
        username: text_of(v, "username"),
    })
}

fn parse_chat(v: &Value) -> Option<TgChat> {
    let kind = match v.get("type")?.as_str()? {
        "private" => TelegramChatKind::Private,
        "group" => TelegramChatKind::Group,
        "supergroup" => TelegramChatKind::Supergroup,
        "channel" => TelegramChatKind::Channel,
        _ => return None,
    };
    let username = text_of(v, "username");
    let mut title = text_of(v, "title").unwrap_or_else(|| full_name(v));
    if title.is_empty() {
        title = username.clone().unwrap_or_default();
    }
    Some(TgChat { id: v.get("id")?.as_i64()?, kind, title, username })
}

const MEDIA_KEYS: [&str; 12] = [
    "photo",
    "document",
    "audio",
    "video",
    "voice",
    "video_note",
    "sticker",
    "animation",
    "contact",
    "location",
    "poll",
    "venue",
];

fn parse_message(v: &Value) -> Option<TgMessage> {
    Some(TgMessage {
        message_id: v.get("message_id")?.as_i64()?,
        date: timestamp(v.get("date").and_then(Value::as_i64).unwrap_or_default()),
        chat: parse_chat(v.get("chat")?)?,
        from: v.get("from").and_then(parse_user),
        text: text_of(v, "text").or_else(|| text_of(v, "caption")),
        has_media: MEDIA_KEYS.iter().any(|k| v.get(*k).is_some()),
        reply_to_message_id: v.pointer("/reply_to_message/message_id").and_then(Value::as_i64),
        migrate_to_chat_id: v.get("migrate_to_chat_id").and_then(Value::as_i64),
    })
}

fn parse_callback(v: &Value) -> Option<TgCallback> {
    let message = v.get("message").and_then(|m| {
        Some(TgCallbackMessage { chat: parse_chat(m.get("chat")?)?, message_id: m.get("message_id")?.as_i64()? })
    });
    Some(TgCallback { id: text_of(v, "id")?, from: parse_user(v.get("from")?)?, message, data: text_of(v, "data") })
}

fn parse_membership(v: &Value) -> Option<TgChatMember> {
    let status = v.pointer("/new_chat_member/status").and_then(Value::as_str).unwrap_or_default();
    Some(TgChatMember {
        chat: parse_chat(v.get("chat")?)?,
        from: parse_user(v.get("from")?)?,
        present: !matches!(status, "left" | "kicked"),
    })
}

/// Turns one element of `getUpdates` into an update. Anything this version does not
/// understand becomes [`TgUpdateKind::Other`]: it is still acknowledged with its id.
fn parse_update(v: &Value) -> Option<TgUpdate> {
    let update_id = v.get("update_id")?.as_i64()?;
    let kind = if let Some(m) = v.get("message") {
        parse_message(m).map(TgUpdateKind::Message)
    } else if let Some(m) = v.get("channel_post") {
        parse_message(m).map(TgUpdateKind::ChannelPost)
    } else if let Some(c) = v.get("callback_query") {
        parse_callback(c).map(TgUpdateKind::Callback)
    } else if let Some(c) = v.get("my_chat_member") {
        parse_membership(c).map(TgUpdateKind::MyChatMember)
    } else {
        None
    };
    Some(TgUpdate { update_id, kind: kind.unwrap_or(TgUpdateKind::Other) })
}

#[async_trait]
impl TelegramApi for HttpTelegram {
    async fn get_me(&self, token: &str) -> TgResult<TelegramBot> {
        let v = self.call(token, "getMe", &json!({}), CALL_TIMEOUT).await?;
        // Tolerates the identity nested under `user` (newer Bot API answers).
        let user = if v.get("id").is_some() { &v } else { v.get("user").unwrap_or(&v) };
        let id = user.get("id").and_then(Value::as_i64).ok_or_else(|| TgError::Protocol("getMe without id".into()))?;
        Ok(TelegramBot {
            id,
            username: text_of(user, "username").unwrap_or_default(),
            name: full_name(user),
            can_read_group_messages: user.get("can_read_all_group_messages").and_then(Value::as_bool),
        })
    }

    async fn get_webhook_info(&self, token: &str) -> TgResult<TgWebhookInfo> {
        let v = self.call(token, "getWebhookInfo", &json!({}), CALL_TIMEOUT).await?;
        Ok(TgWebhookInfo { url: text_of(&v, "url").unwrap_or_default() })
    }

    async fn get_updates(&self, token: &str, offset: Option<i64>, timeout_secs: u32) -> TgResult<Vec<TgUpdate>> {
        let mut body = json!({ "limit": UPDATES_LIMIT, "timeout": timeout_secs, "allowed_updates": ALLOWED_UPDATES });
        if let Some(o) = offset {
            body["offset"] = json!(o);
        }
        let timeout = Duration::from_secs(u64::from(timeout_secs)) + POLL_MARGIN;
        let v = self.call(token, "getUpdates", &body, timeout).await?;
        let list = v.as_array().ok_or_else(|| TgError::Protocol("getUpdates did not return a list".into()))?;
        list.iter()
            .map(|u| parse_update(u).ok_or_else(|| TgError::Protocol("update without update_id".into())))
            .collect()
    }

    async fn send_message(&self, token: &str, msg: &TgOutgoing) -> TgResult<TgSent> {
        let mut body = json!({
            "chat_id": msg.chat_id,
            "text": msg.text,
            "link_preview_options": { "is_disabled": true },
            "protect_content": msg.protect,
            "disable_notification": msg.silent,
        });
        if msg.html {
            body["parse_mode"] = json!("HTML");
        }
        if let Some(id) = msg.reply_to {
            body["reply_parameters"] = json!({ "message_id": id, "allow_sending_without_reply": true });
        }
        if msg.keyboard.is_some() {
            body["reply_markup"] = keyboard_json(msg.keyboard.as_ref());
        }
        let v = self.paced(token, msg.chat_id, "sendMessage", &body).await?;
        let message_id = v
            .get("message_id")
            .and_then(Value::as_i64)
            .ok_or_else(|| TgError::Protocol("sendMessage without message_id".into()))?;
        let date = v.get("date").and_then(Value::as_i64).map(timestamp).unwrap_or_else(flusso_core::now);
        Ok(TgSent { message_id, date })
    }

    async fn edit_message(&self, token: &str, edit: &TgEdit) -> TgResult<()> {
        let mut body = json!({
            "chat_id": edit.chat_id,
            "message_id": edit.message_id,
            "text": edit.text,
            "link_preview_options": { "is_disabled": true },
            // An empty keyboard removes the buttons.
            "reply_markup": keyboard_json(edit.keyboard.as_ref()),
        });
        if edit.html {
            body["parse_mode"] = json!("HTML");
        }
        self.paced(token, edit.chat_id, "editMessageText", &body).await.map(|_| ())
    }

    async fn answer_callback(&self, token: &str, query_id: &str, text: &str, alert: bool) -> TgResult<()> {
        let mut body = json!({ "callback_query_id": query_id, "show_alert": alert });
        if !text.is_empty() {
            body["text"] = json!(text);
        }
        self.call(token, "answerCallbackQuery", &body, CALL_TIMEOUT).await.map(|_| ())
    }

    async fn set_commands(&self, token: &str, commands: &[TgCommand]) -> TgResult<()> {
        let list: Vec<Value> =
            commands.iter().map(|c| json!({ "command": c.command, "description": c.description })).collect();
        let body = json!({ "commands": list, "scope": { "type": "all_private_chats" } });
        self.call(token, "setMyCommands", &body, CALL_TIMEOUT).await.map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrub_removes_the_token_and_caps_the_text() {
        let token = "123456:SECRETsecretSECRET";
        let s = scrub("bad url /bot123456:SECRETsecretSECRET/getMe and SECRETsecretSECRET again", token);
        assert!(!s.contains("SECRET"), "{s}");
        assert_eq!(scrub(&"x".repeat(500), token).chars().count(), MAX_ERROR_CHARS);
    }

    #[test]
    fn updates_are_parsed_leniently() {
        let u = parse_update(&json!({
            "update_id": 7,
            "message": {
                "message_id": 3, "date": 1_700_000_000,
                "chat": {"id": -5, "type": "supergroup", "title": "Gruppo", "future_field": 1},
                "from": {"id": 9, "is_bot": false, "first_name": "Anna", "last_name": "Rossi", "username": "anna"},
                "caption": "foto", "photo": [{}], "reply_to_message": {"message_id": 2}
            }
        }))
        .unwrap();
        let TgUpdateKind::Message(m) = u.kind else { panic!("message expected") };
        assert_eq!((m.chat.id, m.chat.kind, m.chat.title.as_str()), (-5, TelegramChatKind::Supergroup, "Gruppo"));
        assert_eq!(m.from.unwrap().name, "Anna Rossi");
        assert_eq!((m.text.as_deref(), m.has_media, m.reply_to_message_id), (Some("foto"), true, Some(2)));

        // unknown kinds and malformed members are acknowledged, not fatal
        assert_eq!(parse_update(&json!({"update_id": 8, "edited_message": {}})).unwrap().kind, TgUpdateKind::Other);
        assert_eq!(parse_update(&json!({"update_id": 9, "message": {"chat": {}}})).unwrap().kind, TgUpdateKind::Other);
        assert!(parse_update(&json!({"message": {}})).is_none());

        let u = parse_update(&json!({"update_id": 10, "my_chat_member": {
            "chat": {"id": 4, "type": "private", "first_name": "Ugo"},
            "from": {"id": 4, "first_name": "Ugo"},
            "new_chat_member": {"status": "kicked"}
        }}))
        .unwrap();
        assert!(matches!(u.kind, TgUpdateKind::MyChatMember(TgChatMember { present: false, .. })));
    }

    #[tokio::test(start_paused = true)]
    async fn pacing_spaces_messages_per_chat_group_and_overall() {
        let pacer = Pacer { pacing: Pacing::default(), state: Mutex::new(PacerState::default()) };
        let start = Instant::now();
        assert_eq!(pacer.reserve(1), start);
        assert_eq!(pacer.reserve(1), start + Duration::from_millis(1100));
        assert_eq!(pacer.reserve(2), start, "another chat does not wait");
        // 20 per minute in a group: the 21st waits for the first to be a minute old
        let pacer = Pacer {
            pacing: Pacing { per_chat: Duration::ZERO, group_per_minute: 20, global_per_second: 0 },
            state: Mutex::new(PacerState::default()),
        };
        for _ in 0..20 {
            assert_eq!(pacer.reserve(-7), start);
        }
        assert_eq!(pacer.reserve(-7), start + Duration::from_secs(60));
        // 20 per second overall
        let pacer = Pacer {
            pacing: Pacing { per_chat: Duration::ZERO, group_per_minute: 0, global_per_second: 20 },
            state: Mutex::new(PacerState::default()),
        };
        for chat in 0..20 {
            assert_eq!(pacer.reserve(chat), start);
        }
        assert_eq!(pacer.reserve(99), start + Duration::from_secs(1));
    }
}
