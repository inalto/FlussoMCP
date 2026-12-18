//! In-memory Telegram client for the tests: the real Bot API is never called. Shared with the
//! `flusso-telegram` tests (`#[path]` on `common/mod.rs`).

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use flusso_core::models::{TELEGRAM_SECRET_REF, TelegramBot, TelegramChat, TelegramChatAccess, TelegramChatKind};
use flusso_core::telegram::{
    TelegramApi, TgCallback, TgCallbackMessage, TgChat, TgChatMember, TgCommand, TgEdit, TgError, TgMessage,
    TgOutgoing, TgResult, TgSent, TgUpdate, TgUpdateKind, TgUser, TgWebhookInfo,
};

use super::Harness;

/// A token with the shape of a real one. It never reaches the network.
pub const TG_TOKEN: &str = "123456789:TEST-fake-token-not-real-aaaaaaaaaaa";
pub const BOT_ID: i64 = 123_456_789;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TgCall {
    GetMe,
    GetWebhookInfo,
    GetUpdates { offset: Option<i64>, timeout_secs: u32 },
    Send(TgOutgoing),
    Edit(TgEdit),
    Answer { query_id: String, text: String, alert: bool },
    SetCommands(Vec<TgCommand>),
}

/// In-memory [`TelegramApi`]: records every call, serves a queue of updates like `getUpdates`
/// does (an offset confirms the older ones) and fails on demand.
pub struct FakeTelegram {
    pub calls: Mutex<Vec<TgCall>>,
    pub bot: Mutex<TelegramBot>,
    pub webhook_url: Mutex<String>,
    /// Tokens seen (every call must carry the configured one).
    pub tokens: Mutex<BTreeSet<String>>,
    updates: Mutex<VecDeque<TgUpdate>>,
    errors: Mutex<HashMap<&'static str, VecDeque<TgError>>>,
    /// Error for the long poll that is waiting now (see `break_long_poll`).
    interrupt: Mutex<Option<TgError>>,
    next_update_id: AtomicI64,
    next_message_id: AtomicI64,
    wake: tokio::sync::Notify,
}

impl Default for FakeTelegram {
    fn default() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            bot: Mutex::new(TelegramBot {
                id: BOT_ID,
                username: "flusso_test_bot".into(),
                name: "Flusso Test".into(),
                can_read_group_messages: Some(false),
            }),
            webhook_url: Mutex::new(String::new()),
            tokens: Mutex::new(BTreeSet::new()),
            updates: Mutex::new(VecDeque::new()),
            errors: Mutex::new(HashMap::new()),
            interrupt: Mutex::new(None),
            next_update_id: AtomicI64::new(1000),
            next_message_id: AtomicI64::new(5000),
            wake: tokio::sync::Notify::new(),
        }
    }
}

impl FakeTelegram {
    fn record(&self, token: &str, call: TgCall) {
        self.tokens.lock().unwrap().insert(token.to_owned());
        self.calls.lock().unwrap().push(call);
    }

    fn scripted(&self, method: &'static str) -> TgResult<()> {
        match self.errors.lock().unwrap().get_mut(method).and_then(VecDeque::pop_front) {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// The next call of `method` (`get_me`, `get_webhook_info`, `get_updates`, `send_message`,
    /// `edit_message`, `answer_callback`, `set_commands`) fails with `error`.
    pub fn fail_next(&self, method: &'static str, error: TgError) {
        self.errors.lock().unwrap().entry(method).or_default().push_back(error);
    }

    /// Ends the long poll that is waiting now with `error`, as Telegram does with a 409 when
    /// another program starts polling the same bot.
    pub fn break_long_poll(&self, error: TgError) {
        *self.interrupt.lock().unwrap() = Some(error);
        self.wake.notify_waiters();
    }

    /// Queues an update as Telegram would; returns its `update_id`.
    pub fn push(&self, kind: TgUpdateKind) -> i64 {
        let update_id = self.next_update_id.fetch_add(1, Ordering::SeqCst);
        self.updates.lock().unwrap().push_back(TgUpdate { update_id, kind });
        self.wake.notify_waiters();
        update_id
    }

    /// An update to hand to the service directly (not through the queue).
    pub fn update(&self, kind: TgUpdateKind) -> TgUpdate {
        TgUpdate { update_id: self.next_update_id.fetch_add(1, Ordering::SeqCst), kind }
    }

    pub fn queued(&self) -> usize {
        self.updates.lock().unwrap().len()
    }

    pub fn sent(&self) -> Vec<TgOutgoing> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter_map(|c| match c {
                TgCall::Send(m) => Some(m.clone()),
                _ => None,
            })
            .collect()
    }

    pub fn edits(&self) -> Vec<TgEdit> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter_map(|c| match c {
                TgCall::Edit(e) => Some(e.clone()),
                _ => None,
            })
            .collect()
    }

    /// `(text, alert)` of every callback answer, in order.
    pub fn answers(&self) -> Vec<(String, bool)> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter_map(|c| match c {
                TgCall::Answer { text, alert, .. } => Some((text.clone(), *alert)),
                _ => None,
            })
            .collect()
    }

    /// `(offset, timeout)` of every `getUpdates`, in order.
    pub fn polls(&self) -> Vec<(Option<i64>, u32)> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter_map(|c| match c {
                TgCall::GetUpdates { offset, timeout_secs } => Some((*offset, *timeout_secs)),
                _ => None,
            })
            .collect()
    }

    pub fn count(&self, f: impl Fn(&TgCall) -> bool) -> usize {
        self.calls.lock().unwrap().iter().filter(|c| f(c)).count()
    }

    pub fn clear_calls(&self) {
        self.calls.lock().unwrap().clear();
    }

    /// The message id the next `send_message` will get.
    pub fn peek_message_id(&self) -> i64 {
        self.next_message_id.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl TelegramApi for FakeTelegram {
    async fn get_me(&self, token: &str) -> TgResult<TelegramBot> {
        self.record(token, TgCall::GetMe);
        self.scripted("get_me")?;
        Ok(self.bot.lock().unwrap().clone())
    }

    async fn get_webhook_info(&self, token: &str) -> TgResult<TgWebhookInfo> {
        self.record(token, TgCall::GetWebhookInfo);
        self.scripted("get_webhook_info")?;
        Ok(TgWebhookInfo { url: self.webhook_url.lock().unwrap().clone() })
    }

    async fn get_updates(&self, token: &str, offset: Option<i64>, timeout_secs: u32) -> TgResult<Vec<TgUpdate>> {
        self.record(token, TgCall::GetUpdates { offset, timeout_secs });
        self.scripted("get_updates")?;
        let take = |q: &mut VecDeque<TgUpdate>| {
            if let Some(o) = offset {
                q.retain(|u| u.update_id >= o);
            }
            q.iter().take(100).cloned().collect::<Vec<_>>()
        };
        let waiting = self.wake.notified();
        tokio::pin!(waiting);
        waiting.as_mut().enable();
        let ready = take(&mut self.updates.lock().unwrap());
        if !ready.is_empty() || timeout_secs == 0 {
            return Ok(ready);
        }
        let _ = tokio::time::timeout(Duration::from_secs(u64::from(timeout_secs)), waiting).await;
        if let Some(e) = self.interrupt.lock().unwrap().take() {
            return Err(e);
        }
        Ok(take(&mut self.updates.lock().unwrap()))
    }

    async fn send_message(&self, token: &str, msg: &TgOutgoing) -> TgResult<TgSent> {
        self.record(token, TgCall::Send(msg.clone()));
        self.scripted("send_message")?;
        Ok(TgSent { message_id: self.next_message_id.fetch_add(1, Ordering::SeqCst), date: flusso_core::now() })
    }

    async fn edit_message(&self, token: &str, edit: &TgEdit) -> TgResult<()> {
        self.record(token, TgCall::Edit(edit.clone()));
        self.scripted("edit_message")
    }

    async fn answer_callback(&self, token: &str, query_id: &str, text: &str, alert: bool) -> TgResult<()> {
        self.record(token, TgCall::Answer { query_id: query_id.to_owned(), text: text.to_owned(), alert });
        self.scripted("answer_callback")
    }

    async fn set_commands(&self, token: &str, commands: &[TgCommand]) -> TgResult<()> {
        self.record(token, TgCall::SetCommands(commands.to_vec()));
        self.scripted("set_commands")
    }
}

pub fn tg_user(id: i64, name: &str) -> TgUser {
    TgUser { id, is_bot: false, name: name.to_owned(), username: Some(name.to_lowercase().replace(' ', "_")) }
}

pub fn tg_private_chat(user: &TgUser) -> TgChat {
    TgChat { id: user.id, kind: TelegramChatKind::Private, title: user.name.clone(), username: user.username.clone() }
}

pub fn tg_group(id: i64, title: &str) -> TgChat {
    TgChat { id, kind: TelegramChatKind::Group, title: title.to_owned(), username: None }
}

static TG_MESSAGE_SEQ: AtomicI64 = AtomicI64::new(1);

/// A text message sent now by `from` in `chat`.
pub fn tg_message(chat: &TgChat, from: &TgUser, text: &str) -> TgMessage {
    TgMessage {
        message_id: TG_MESSAGE_SEQ.fetch_add(1, Ordering::SeqCst),
        date: flusso_core::now(),
        chat: chat.clone(),
        from: Some(from.clone()),
        text: Some(text.to_owned()),
        has_media: false,
        reply_to_message_id: None,
        migrate_to_chat_id: None,
    }
}

/// A private message to the bot.
pub fn tg_private(from: &TgUser, text: &str) -> TgUpdateKind {
    TgUpdateKind::Message(tg_message(&tg_private_chat(from), from, text))
}

/// A button press on the message `message_id` of the private chat with `from`.
pub fn tg_callback(from: &TgUser, message_id: i64, data: &str) -> TgUpdateKind {
    TgUpdateKind::Callback(TgCallback {
        id: format!("cb{}", TG_MESSAGE_SEQ.fetch_add(1, Ordering::SeqCst)),
        from: from.clone(),
        message: Some(TgCallbackMessage { chat: tg_private_chat(from), message_id }),
        data: Some(data.to_owned()),
    })
}

pub fn tg_membership(chat: &TgChat, from: &TgUser, present: bool) -> TgUpdateKind {
    TgUpdateKind::MyChatMember(TgChatMember { chat: chat.clone(), from: from.clone(), present })
}

impl Harness {
    /// Connects a fake bot: token in the vault, identity stored, client given to the engine.
    pub fn with_telegram(&self) -> Arc<FakeTelegram> {
        let fake = Arc::new(FakeTelegram::default());
        self.vault.put(TELEGRAM_SECRET_REF, TG_TOKEN).unwrap();
        self.store.set_telegram_bot(&fake.bot.lock().unwrap().clone()).unwrap();
        self.engine.set_telegram(fake.clone());
        fake
    }

    /// A chat the user allowed.
    pub fn allowed_chat(&self, tg_chat_id: i64, kind: TelegramChatKind, title: &str) -> TelegramChat {
        let chat = self.store.observe_telegram_chat(tg_chat_id, kind, title, None).unwrap();
        self.store.set_telegram_chat_access(&chat.id, TelegramChatAccess::Allowed).unwrap()
    }
}
