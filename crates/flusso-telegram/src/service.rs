//! `TelegramService`: state, lifecycle, polling loop and the calls used by the desktop
//! commands (DESIGN.md sections 11.4, 11.5, 11.11).

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use flusso_core::models::{
    ActivityKind, ActivityOrigin, ConnectionTestResult, NewActivity, Settings, TELEGRAM_SECRET_REF, TelegramApprover,
    TelegramChat, TelegramChatAccess, TelegramConflictReason, TelegramConnection, TelegramLink, TelegramLinkFailure,
    TelegramStatus,
};
use flusso_core::store::MAX_APPROVERS;
use flusso_core::telegram::{TelegramApi, TgEdit, TgError, TgKeyboard, TgOutgoing, TgResult, TgSent, html_escape};
use flusso_core::{AppEvent, CoreError, EventBus, SecretVault, Store, Zeroizing, now};
use flusso_engine::Engine;
use tokio::sync::{Notify, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::link::{LinkCode, new_code, new_nonce};
use crate::texts::{Texts, texts};

/// Timings of the service. The defaults are the ones of the design; tests shrink them.
#[derive(Debug, Clone)]
pub struct ServiceConfig {
    /// Long poll timeout of `getUpdates`.
    pub poll_timeout_secs: u32,
    /// A batch is live only if it arrived within this time of the previous poll's return.
    pub live_window: Duration,
    /// Bot commands older than this are ignored.
    pub command_max_age: Duration,
    /// Wait after a queue change before reconciling (same as the desktop notifications).
    pub debounce: Duration,
    /// Periodic reconciliation.
    pub tick: Duration,
    /// How long a button press waits for the outcome before answering "taken in charge".
    pub approve_wait: Duration,
    /// Validity of the second confirmation of an irreversible action.
    pub confirm_window: Duration,
    /// Validity of a link code.
    pub link_ttl: Duration,
    pub backoff_min: Duration,
    pub backoff_max: Duration,
    /// Retry interval while another consumer or a webhook holds the bot.
    pub conflict_retry: Duration,
    /// A run of conflicts is one episode until the bot has gone this long without one: one
    /// activity row and one renewal of the buttons per episode, and no new link code meanwhile.
    pub conflict_quiet: Duration,
    /// Approval messages sent to one approver by themselves are limited to `cards_per_window`
    /// in this time; what arrives beyond that waits and is sent together, as a list.
    pub card_window: Duration,
    pub cards_per_window: usize,
    /// Edits that keep failing for network reasons are given up after this long.
    pub edit_retry_max: Duration,
    /// At most one "unauthorized attempt" activity row per interval.
    pub auth_log_interval: Duration,
    /// `stop()` waits this long for the loops before aborting them.
    pub stop_timeout: Duration,
    /// Shown by `/status`.
    pub app_version: String,
}

impl Default for ServiceConfig {
    fn default() -> Self {
        Self {
            poll_timeout_secs: 25,
            live_window: Duration::from_secs(60),
            command_max_age: Duration::from_secs(120),
            debounce: Duration::from_millis(1500),
            tick: Duration::from_secs(30),
            approve_wait: Duration::from_secs(2),
            confirm_window: Duration::from_secs(60),
            link_ttl: Duration::from_secs(600),
            backoff_min: Duration::from_secs(2),
            backoff_max: Duration::from_secs(60),
            conflict_retry: Duration::from_secs(30),
            conflict_quiet: Duration::from_secs(600),
            card_window: Duration::from_secs(60),
            cards_per_window: 3,
            edit_retry_max: Duration::from_secs(48 * 3600),
            auth_log_interval: Duration::from_secs(10),
            stop_timeout: Duration::from_secs(2),
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
        }
    }
}

/// Errors of the calls made by the app. `code()` is the stable code of the UI contract.
#[derive(Debug, thiserror::Error)]
pub enum ServiceError {
    #[error("Telegram rejected the bot token")]
    AuthFailed,
    #[error("{0}")]
    Network(String),
    #[error("{0}")]
    Conflict(Conflict),
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Core(#[from] CoreError),
}

/// Why a request cannot be done now.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Conflict {
    #[error("this bot has a webhook: it belongs to another service. Use a dedicated bot")]
    Webhook,
    #[error("a different bot is already configured: disconnect it before using another one")]
    DifferentBot,
    #[error("the bot is not online")]
    NotOnline,
    #[error("another program used this bot a moment ago: no link code until that is sorted out")]
    RecentConflict,
    #[error("no more approvers can be linked")]
    TooManyApprovers,
    #[error("Telegram reported a conflict: {0}")]
    Telegram(String),
}

impl ServiceError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::AuthFailed => "auth_failed",
            Self::Network(_) => "network",
            Self::Conflict(_) => "conflict",
            Self::Invalid(_) => "invalid_input",
            Self::Core(CoreError::NotFound { .. }) => "not_found",
            Self::Core(CoreError::Conflict(_)) => "conflict",
            Self::Core(CoreError::InvalidInput(_)) => "invalid_input",
            Self::Core(_) => "internal",
        }
    }
}

impl From<TgError> for ServiceError {
    fn from(e: TgError) -> Self {
        match e {
            TgError::Unauthorized => Self::AuthFailed,
            TgError::Conflict(m) => Self::Conflict(Conflict::Telegram(m)),
            other => Self::Network(other.to_string()),
        }
    }
}

pub type ServiceResult<T> = std::result::Result<T, ServiceError>;

/// `error_code` of [`TelegramService::test`] when the bot answers but a test message did not
/// reach an approver.
pub const TEST_NOT_DELIVERED: &str = "not_delivered";

#[derive(Default)]
pub(crate) struct State {
    /// `None` while the loops are not running: the status is then derived from the settings.
    pub connection: Option<TelegramConnection>,
    pub link: Option<LinkCode>,
    pub link_failure: Option<TelegramLinkFailure>,
    pub last_auth_log: Option<Instant>,
    pub unauthorized_logged: bool,
    /// Version announced by the updater (shown by `/status`).
    pub available_update: Option<String>,
    /// Last 409 from `getUpdates` (somebody else used the token). See `conflict_quiet`.
    pub last_conflict: Option<Instant>,
    /// The buttons must be renewed at the next return online (once per conflict episode).
    pub renew_nonces: bool,
    /// Stopped on purpose (quit, update install): nothing restarts polling until `release()`.
    pub held: bool,
    /// When the latest approval messages were sent to each approver (see `card_window`).
    pub sent_cards: HashMap<String, VecDeque<Instant>>,
    /// A pass is already scheduled for when the next approval message may leave.
    pub wake_scheduled: bool,
    /// Last "this command arrived late" answer per approver.
    pub stale_replies: HashMap<String, Instant>,
}

struct Running {
    cancel: watch::Sender<bool>,
    tasks: Vec<JoinHandle<()>>,
}

pub(crate) struct Inner {
    pub engine: Engine,
    pub store: Store,
    pub vault: SecretVault,
    pub events: EventBus,
    pub api: Arc<dyn TelegramApi>,
    pub cfg: ServiceConfig,
    pub state: Mutex<State>,
    run: Mutex<Option<Running>>,
    /// Starting, stopping and changing the token happen one at a time: a `refresh` can never
    /// slip between the stop and the start of a `connect`.
    lifecycle: tokio::sync::Mutex<()>,
    /// One reconciliation at a time.
    pub reconcile_lock: tokio::sync::Mutex<()>,
    /// Updates are handled one at a time, in order.
    pub update_lock: tokio::sync::Mutex<()>,
    wake: Notify,
}

/// The Telegram side of the app. Cheap to clone.
#[derive(Clone)]
pub struct TelegramService {
    pub(crate) inner: Arc<Inner>,
}

impl std::fmt::Debug for TelegramService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TelegramService").finish_non_exhaustive()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Resolves once the stop signal is raised (or its sender is gone).
async fn cancelled(rx: &mut watch::Receiver<bool>) {
    while !*rx.borrow() {
        if rx.changed().await.is_err() {
            return;
        }
    }
}

/// `true` if the wait completed, `false` if the service is stopping.
async fn sleep_or_stop(d: Duration, cancel: &mut watch::Receiver<bool>) -> bool {
    tokio::select! {
        _ = tokio::time::sleep(d) => true,
        _ = cancelled(cancel) => false,
    }
}

/// `d` ±20%.
fn jitter(d: Duration) -> Duration {
    d.mul_f64(rand::random_range(0.8..=1.2))
}

/// `123456789:AA...`: digits, a colon and at least 30 URL-safe characters.
fn plausible_token(token: &str) -> bool {
    token.split_once(':').is_some_and(|(id, secret)| {
        (5..=20).contains(&id.len())
            && id.bytes().all(|b| b.is_ascii_digit())
            && (30..=128).contains(&secret.len())
            && secret.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    })
}

impl TelegramService {
    /// `api` must be the same instance given to `Engine::set_telegram`, so that the service
    /// and the engine share one send pacing.
    pub fn new(engine: Engine, vault: SecretVault, api: Arc<dyn TelegramApi>, cfg: ServiceConfig) -> Self {
        let store = engine.store().clone();
        let events = engine.events().clone();
        Self {
            inner: Arc::new(Inner {
                engine,
                store,
                vault,
                events,
                api,
                cfg,
                state: Mutex::new(State::default()),
                run: Mutex::new(None),
                lifecycle: tokio::sync::Mutex::new(()),
                reconcile_lock: tokio::sync::Mutex::new(()),
                update_lock: tokio::sync::Mutex::new(()),
                wake: Notify::new(),
            }),
        }
    }

    // ------------------------------------------------------------------------- helpers

    /// The bot token, straight from the vault. Never stored elsewhere, never logged.
    pub(crate) fn token(&self) -> Option<Zeroizing<String>> {
        match self.inner.vault.get(TELEGRAM_SECRET_REF) {
            Ok(t) => t,
            Err(e) => {
                tracing::warn!(error = %e, "cannot read the Telegram token from the vault");
                None
            }
        }
    }

    pub(crate) fn settings(&self) -> Settings {
        self.inner.store.get_settings().unwrap_or_default()
    }

    pub(crate) fn texts(&self) -> &'static Texts {
        texts(self.settings().ui.language)
    }

    pub(crate) fn log(&self, entry: NewActivity) {
        self.inner.engine.log_activity(entry);
    }

    pub(crate) fn publish_status(&self) {
        self.inner.events.publish(AppEvent::Telegram(self.status()));
    }

    /// Asks the reconcile loop for a pass now (no effect while the service is stopped).
    pub(crate) fn wake_reconcile(&self) {
        self.inner.wake.notify_one();
    }

    /// A control message of the bot: HTML, never forwardable.
    pub(crate) async fn send_html(
        &self,
        token: &str,
        chat_id: i64,
        text: String,
        keyboard: Option<TgKeyboard>,
    ) -> TgResult<TgSent> {
        let msg = TgOutgoing { chat_id, text, html: true, keyboard, protect: true, silent: false, reply_to: None };
        self.inner.api.send_message(token, &msg).await
    }

    fn set_connection(&self, connection: Option<TelegramConnection>) {
        let changed = {
            let mut st = lock(&self.inner.state);
            let changed = st.connection != connection;
            st.connection = connection;
            changed
        };
        if changed {
            self.publish_status();
        }
    }

    fn connection(&self) -> Option<TelegramConnection> {
        lock(&self.inner.state).connection.clone()
    }

    /// Why the loops should not run, if so.
    fn idle_connection(&self) -> Option<TelegramConnection> {
        if !self.inner.vault.contains(TELEGRAM_SECRET_REF).unwrap_or(false) {
            Some(TelegramConnection::NotConfigured)
        } else if !self.settings().telegram.enabled {
            Some(TelegramConnection::Disabled)
        } else {
            None
        }
    }

    // ------------------------------------------------------------------------ lifecycle

    pub fn status(&self) -> TelegramStatus {
        let store = &self.inner.store;
        let bot = store.telegram_bot().ok().flatten();
        let (link, link_failure, connection) = {
            let mut st = lock(&self.inner.state);
            if st.link.as_ref().is_some_and(|l| now() > l.expires_at) {
                st.link = None;
                st.link_failure = Some(TelegramLinkFailure::Expired);
            }
            (st.link.clone(), st.link_failure, st.connection.clone())
        };
        let connection = connection.unwrap_or_else(|| self.idle_connection().unwrap_or(TelegramConnection::Stopped));
        let (approvers, chats_allowed, chats_pending) = store.telegram_counts().unwrap_or_default();
        let link = link.zip(bot.as_ref()).map(|(l, b)| TelegramLink {
            url: format!("https://t.me/{}?start={}", b.username, l.code),
            code: l.code,
            expires_at: l.expires_at,
            wrong_attempts: l.attempts,
        });
        TelegramStatus {
            connection,
            bot,
            approvers,
            chats_allowed,
            chats_pending,
            link,
            link_failure,
            needs_review: store.telegram_needs_review().unwrap_or(false),
        }
    }

    /// Starts polling if a token is saved and the bot is switched on. Idempotent; does nothing
    /// while the service is held stopped or another lifecycle call is deciding. Must be called
    /// inside a Tokio runtime.
    pub fn start(&self) {
        if let Ok(_lifecycle) = self.inner.lifecycle.try_lock() {
            self.start_locked();
        }
    }

    fn start_locked(&self) {
        let mut run = lock(&self.inner.run);
        if run.as_ref().is_some_and(|r| r.tasks.iter().any(|t| !t.is_finished())) {
            return;
        }
        *run = None;
        if lock(&self.inner.state).held || self.idle_connection().is_some() {
            drop(run);
            self.set_connection(None);
            self.publish_status();
            return;
        }
        let (cancel, rx) = watch::channel(false);
        lock(&self.inner.state).connection = Some(TelegramConnection::Connecting);
        let tasks =
            vec![tokio::spawn(self.clone().poll_loop(rx.clone())), tokio::spawn(self.clone().reconcile_loop(rx))];
        *run = Some(Running { cancel, tasks });
        drop(run);
        self.publish_status();
    }

    /// Stops polling: the long poll in flight is cancelled and the loops end within
    /// `stop_timeout`. Nothing is deleted.
    pub async fn stop(&self) {
        let _lifecycle = self.inner.lifecycle.lock().await;
        self.stop_locked().await;
    }

    async fn stop_locked(&self) {
        let running = lock(&self.inner.run).take();
        if let Some(r) = running {
            let _ = r.cancel.send(true);
            for mut task in r.tasks {
                if tokio::time::timeout(self.inner.cfg.stop_timeout, &mut task).await.is_err() {
                    task.abort();
                }
            }
        }
        self.set_connection(None);
    }

    /// Stops polling and keeps it stopped whatever happens to the settings meanwhile (the app
    /// is quitting or installing an update). Only [`TelegramService::release`] starts it again.
    pub async fn stop_and_hold(&self) {
        let _lifecycle = self.inner.lifecycle.lock().await;
        lock(&self.inner.state).held = true;
        self.stop_locked().await;
    }

    /// Ends [`TelegramService::stop_and_hold`] and starts polling again (the update could not
    /// be installed).
    pub async fn release(&self) {
        let _lifecycle = self.inner.lifecycle.lock().await;
        lock(&self.inner.state).held = false;
        self.start_locked();
    }

    /// Brings the service in line with the settings (called when the Telegram preferences
    /// change, after an import or a restore): starts or stops polling as needed. Switching the
    /// bot back on closes the "review approvers and chats" request.
    pub async fn refresh(&self) {
        let _lifecycle = self.inner.lifecycle.lock().await;
        let should_run = self.idle_connection().is_none();
        if should_run
            && self.inner.store.telegram_needs_review().unwrap_or(false)
            && let Err(e) = self.inner.store.set_telegram_needs_review(false)
        {
            tracing::warn!(error = %e, "cannot clear the Telegram review flag");
        }
        if lock(&self.inner.state).held {
            self.publish_status();
            return;
        }
        let running = lock(&self.inner.run).is_some();
        if should_run && !running {
            self.start_locked();
        } else if !should_run && running {
            self.stop_locked().await;
        } else {
            if should_run {
                self.wake_reconcile();
            }
            self.publish_status();
        }
    }

    // --------------------------------------------------------------------- bot and token

    /// Checks the token (`getMe`, no webhook), saves it in the vault and starts the service.
    /// Replacing the token is allowed only for the same bot.
    pub async fn connect(&self, token: &str) -> ServiceResult<TelegramStatus> {
        let token = token.trim();
        if !plausible_token(token) {
            return Err(ServiceError::Invalid("this does not look like a Telegram bot token".into()));
        }
        let api = &self.inner.api;
        let bot = api.get_me(token).await?;
        if !api.get_webhook_info(token).await?.url.is_empty() {
            return Err(ServiceError::Conflict(Conflict::Webhook));
        }
        let store = &self.inner.store;
        let _lifecycle = self.inner.lifecycle.lock().await;
        let configured = self.inner.vault.contains(TELEGRAM_SECRET_REF)?;
        if configured && store.telegram_bot()?.is_some_and(|known| known.id != bot.id) {
            return Err(ServiceError::Conflict(Conflict::DifferentBot));
        }
        self.stop_locked().await;
        self.inner.vault.put(TELEGRAM_SECRET_REF, token)?;
        store.set_telegram_bot(&bot)?;
        {
            // A token Telegram accepts ends whatever was wrong with the previous one. The
            // buttons already sent are still renewed at the next return online, if that was due.
            let mut st = lock(&self.inner.state);
            st.unauthorized_logged = false;
            st.last_conflict = None;
        }
        let handle = html_free(&bot.username);
        self.log(NewActivity::system(if configured {
            format!("Token del bot Telegram sostituito: @{handle}")
        } else {
            format!("Bot Telegram collegato: @{handle}")
        }));
        self.start_locked();
        Ok(self.status())
    }

    /// Forgets the bot: token, approvers, chats, messages, their tags and rules. The buttons of
    /// the open approval messages are removed first (best effort, 5 s).
    pub async fn disconnect(&self) -> ServiceResult<TelegramStatus> {
        if let Some(token) = self.token() {
            let _ = tokio::time::timeout(Duration::from_secs(5), self.strip_buttons(&token, None)).await;
        }
        let _lifecycle = self.inner.lifecycle.lock().await;
        self.stop_locked().await;
        let had_token = self.inner.vault.delete(TELEGRAM_SECRET_REF)?;
        self.inner.store.delete_all_telegram()?;
        {
            let mut st = lock(&self.inner.state);
            st.link = None;
            st.link_failure = None;
            st.unauthorized_logged = false;
            st.last_conflict = None;
            st.renew_nonces = false;
            st.sent_cards.clear();
            st.stale_replies.clear();
        }
        if had_token {
            self.log(NewActivity::system("Bot Telegram scollegato"));
        }
        self.publish_status();
        Ok(self.status())
    }

    /// Replaces the open approval messages (of one approver, or of all) with a notice without
    /// buttons.
    async fn strip_buttons(&self, token: &str, approver_id: Option<&str>) {
        let Ok(notices) = self.inner.store.open_telegram_notices() else { return };
        for n in notices.iter().filter(|n| approver_id.is_none_or(|a| n.approver_id == a)) {
            let edit = TgEdit {
                chat_id: n.tg_chat_id,
                message_id: n.tg_message_id,
                text: crate::texts::texts_for_code(&n.language).unlinked.to_owned(),
                html: false,
                keyboard: None,
            };
            if let Err(e) = self.inner.api.edit_message(token, &edit).await {
                tracing::debug!(error = %e, "cannot remove the buttons of an approval message");
            }
        }
    }

    /// `getMe` with the saved token and a test message to every approver.
    pub async fn test(&self) -> ConnectionTestResult {
        let t = self.texts();
        let english = t.code == "en";
        let fail = |code: &str, message: String| ConnectionTestResult {
            ok: false,
            message,
            latency_ms: None,
            details: vec![],
            error_code: Some(code.to_owned()),
        };
        let Some(token) = self.token() else {
            let m = if english { "No bot is configured." } else { "Nessun bot configurato." };
            return fail("not_found", m.to_owned());
        };
        let started = std::time::Instant::now();
        let bot = match self.inner.api.get_me(&token).await {
            Ok(b) => b,
            Err(e) => {
                let e = ServiceError::from(e);
                let m = match (&e, english) {
                    (ServiceError::AuthFailed, false) => "Telegram non accetta il token del bot.".to_owned(),
                    (ServiceError::AuthFailed, true) => "Telegram does not accept the bot token.".to_owned(),
                    (_, false) => "Telegram non è raggiungibile.".to_owned(),
                    (_, true) => "Telegram cannot be reached.".to_owned(),
                };
                return fail(e.code(), m);
            }
        };
        let latency_ms = u64::try_from(started.elapsed().as_millis()).ok();
        let mut details = Vec::new();
        let (mut delivered, mut failed) = (0usize, Vec::new());
        for a in self.inner.store.list_telegram_approvers().unwrap_or_default() {
            let sent = self.send_html(&token, a.tg_chat_id, html_escape(t.test_message), None).await;
            let outcome = match (sent.is_ok(), english) {
                (true, false) => "messaggio di prova inviato",
                (true, true) => "test message sent",
                (false, false) => "messaggio di prova non consegnato",
                (false, true) => "test message not delivered",
            };
            details.push(format!("{}: {outcome}", a.name));
            match sent {
                Ok(_) => delivered += 1,
                Err(_) => failed.push(a.name),
            }
        }
        // The point of the test is that the phone receives: a message that did not arrive is a
        // failure, even though the bot itself answers.
        let ok = failed.is_empty();
        ConnectionTestResult {
            ok,
            message: t.test_outcome(&bot.username, delivered, &failed),
            latency_ms,
            details,
            error_code: (!ok).then(|| TEST_NOT_DELIVERED.to_owned()),
        }
    }

    // ----------------------------------------------------------------------- approvers

    /// Creates the one-time code an approver sends to the bot. A new code cancels the previous
    /// one. Requires the bot to be online.
    pub fn link_start(&self) -> ServiceResult<TelegramLink> {
        if !matches!(self.connection(), Some(TelegramConnection::Online { .. })) {
            return Err(ServiceError::Conflict(Conflict::NotOnline));
        }
        // Somebody else polled this bot a moment ago: they would read the code as it is sent.
        if self.in_conflict_episode() {
            return Err(ServiceError::Conflict(Conflict::RecentConflict));
        }
        let store = &self.inner.store;
        if store.list_telegram_approvers()?.len() >= MAX_APPROVERS {
            return Err(ServiceError::Conflict(Conflict::TooManyApprovers));
        }
        let bot = store.telegram_bot()?.ok_or(ServiceError::Conflict(Conflict::NotOnline))?;
        let ttl = chrono::Duration::from_std(self.inner.cfg.link_ttl).unwrap_or_else(|_| chrono::Duration::minutes(10));
        let link = LinkCode { code: new_code(), expires_at: now() + ttl, attempts: 0, wrong_by: HashMap::new() };
        {
            let mut st = lock(&self.inner.state);
            st.link = Some(link.clone());
            st.link_failure = None;
        }
        // The page learns about the expiry without polling.
        let svc = self.clone();
        let code = link.code.clone();
        let wait = self.inner.cfg.link_ttl;
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            let expired = {
                let mut st = lock(&svc.inner.state);
                let same = st.link.as_ref().is_some_and(|l| l.code == code);
                if same {
                    st.link = None;
                    st.link_failure = Some(TelegramLinkFailure::Expired);
                }
                same
            };
            if expired {
                svc.publish_status();
            }
        });
        self.publish_status();
        Ok(TelegramLink {
            url: format!("https://t.me/{}?start={}", bot.username, link.code),
            code: link.code,
            expires_at: link.expires_at,
            wrong_attempts: 0,
        })
    }

    /// A 409 was seen less than `conflict_quiet` ago.
    fn in_conflict_episode(&self) -> bool {
        let quiet = self.inner.cfg.conflict_quiet;
        lock(&self.inner.state).last_conflict.is_some_and(|t| t.elapsed() <= quiet)
    }

    /// Drops the link code being waited for, if any, because the token may be in other hands
    /// (409) or is no longer ours (401): whoever polls the bot reads the code as it arrives.
    fn interrupt_link(&self) {
        let dropped = {
            let mut st = lock(&self.inner.state);
            let dropped = st.link.take().is_some();
            if dropped {
                st.link_failure = Some(TelegramLinkFailure::Interrupted);
            }
            dropped
        };
        if dropped {
            self.publish_status();
        }
    }

    pub fn link_cancel(&self) {
        {
            let mut st = lock(&self.inner.state);
            st.link = None;
            st.link_failure = None;
        }
        self.publish_status();
    }

    /// Removes an approver: the buttons already sent to them stop working at once.
    pub async fn revoke_approver(&self, id: &str) -> ServiceResult<()> {
        let approver = self.inner.store.get_telegram_approver(id)?;
        // The records (and with them every nonce) go first: nothing can be approved meanwhile.
        let token = self.token();
        let notices: Vec<_> = self
            .inner
            .store
            .open_telegram_notices()?
            .into_iter()
            .filter(|n| n.approver_id == approver.id)
            .map(|n| (n.tg_chat_id, n.tg_message_id, n.language))
            .collect();
        self.inner.store.delete_telegram_approver(&approver.id)?;
        {
            let mut st = lock(&self.inner.state);
            st.sent_cards.remove(&approver.id);
            st.stale_replies.remove(&approver.id);
        }
        self.log(NewActivity::system(format!("Approvatore Telegram rimosso: {}", approver.name)));
        self.publish_status();
        if let Some(token) = token {
            let api = self.inner.api.clone();
            let cleanup = async move {
                for (chat_id, message_id, language) in notices {
                    // The bot is still linked: it is this person who is no longer an approver.
                    let text = crate::texts::texts_for_code(&language).revoked.to_owned();
                    let edit = TgEdit { chat_id, message_id, text, html: false, keyboard: None };
                    let _ = api.edit_message(&token, &edit).await;
                }
            };
            let _ = tokio::time::timeout(Duration::from_secs(5), cleanup).await;
        }
        Ok(())
    }

    // --------------------------------------------------------------------------- chats

    pub fn set_chat_access(&self, id: &str, access: TelegramChatAccess) -> ServiceResult<TelegramChat> {
        let chat = self.inner.store.set_telegram_chat_access(id, access)?;
        self.publish_status();
        Ok(chat)
    }

    /// Forgets a chat and its messages.
    pub fn delete_chat(&self, id: &str) -> ServiceResult<()> {
        self.inner.store.delete_telegram_chat(id)?;
        self.publish_status();
        Ok(())
    }

    pub fn clear_messages(&self, chat_id: &str) -> ServiceResult<()> {
        self.inner.store.get_telegram_chat(chat_id)?;
        self.inner.store.clear_telegram_messages(chat_id)?;
        self.publish_status();
        Ok(())
    }

    // -------------------------------------------------------------------------- update

    /// Tells the approvers that a new version of the app is available, if the user asked for
    /// it. There is no install button on Telegram. The version is remembered for `/status`.
    pub async fn notify_update(&self, version: &str) {
        let version: String = version.chars().filter(|c| !c.is_control()).take(40).collect();
        lock(&self.inner.state).available_update = Some(version.clone());
        let settings = self.settings();
        if !settings.telegram.enabled || !settings.telegram.notify_updates {
            return;
        }
        let Some(token) = self.token() else { return };
        let text = texts(settings.ui.language).update_message(&html_escape(&version));
        for a in self.inner.store.list_telegram_approvers().unwrap_or_default() {
            if let Err(e) = self.send_html(&token, a.tg_chat_id, text.clone(), None).await {
                tracing::debug!(error = %e, "cannot send the update notice to an approver");
            }
        }
    }

    // --------------------------------------------------------------------------- loops

    fn mark_unauthorized(&self) {
        let first = {
            let mut st = lock(&self.inner.state);
            !std::mem::replace(&mut st.unauthorized_logged, true)
        };
        self.interrupt_link();
        self.set_connection(Some(TelegramConnection::Unauthorized));
        if first {
            self.log(NewActivity {
                ok: false,
                kind: ActivityKind::System,
                origin: Some(ActivityOrigin::Telegram),
                ..NewActivity::system("Telegram non accetta più il token del bot: il collegamento è fermo")
            });
        }
    }

    /// Reacts to a failed call of the polling loop. `false` = stop polling.
    async fn poll_error(
        &self,
        e: TgError,
        token: &str,
        backoff: &mut Duration,
        cancel: &mut watch::Receiver<bool>,
    ) -> bool {
        let cfg = &self.inner.cfg;
        match e {
            TgError::Unauthorized => {
                self.mark_unauthorized();
                false
            }
            TgError::RetryAfter(secs) => sleep_or_stop(Duration::from_secs(u64::from(secs) + 1), cancel).await,
            TgError::Conflict(_) => {
                let reason = match self.inner.api.get_webhook_info(token).await {
                    Ok(info) if !info.url.is_empty() => TelegramConflictReason::Webhook,
                    _ => TelegramConflictReason::OtherConsumer,
                };
                // While the other program keeps polling, this branch is taken at every retry:
                // the run of conflicts is one episode, told and acted upon once.
                let new_episode = {
                    let mut st = lock(&self.inner.state);
                    let now = Instant::now();
                    let new = st.last_conflict.is_none_or(|t| now.duration_since(t) > cfg.conflict_quiet);
                    st.last_conflict = Some(now);
                    if new {
                        st.renew_nonces = true;
                    }
                    new
                };
                self.interrupt_link();
                if new_episode {
                    // Somebody else holds the token: possibly a stolen one.
                    self.log(NewActivity {
                        ok: false,
                        origin: Some(ActivityOrigin::Telegram),
                        ..NewActivity::system(match reason {
                            TelegramConflictReason::Webhook => {
                                "Telegram: il bot è collegato a un altro servizio (webhook)"
                            }
                            TelegramConflictReason::OtherConsumer => {
                                "Telegram: un altro programma sta usando questo bot"
                            }
                        })
                    });
                }
                self.set_connection(Some(TelegramConnection::Conflict { reason }));
                sleep_or_stop(cfg.conflict_retry, cancel).await
            }
            other => {
                let wait = jitter(*backoff);
                *backoff = (*backoff * 2).min(cfg.backoff_max);
                let retry_at = chrono::Duration::from_std(wait).ok().map(|w| now() + w);
                self.set_connection(Some(TelegramConnection::Offline { error: other.to_string(), retry_at }));
                sleep_or_stop(wait, cancel).await
            }
        }
    }

    async fn poll_loop(self, mut cancel: watch::Receiver<bool>) {
        let inner = self.inner.clone();
        let cfg = &inner.cfg;
        let api = &inner.api;
        let mut backoff = cfg.backoff_min;
        'connect: loop {
            if *cancel.borrow() {
                return;
            }
            let Some(token) = self.token() else {
                self.set_connection(None);
                return;
            };
            // 1. Identity: the token must still belong to the configured bot.
            let me = tokio::select! {
                r = api.get_me(&token) => r,
                _ = cancelled(&mut cancel) => return,
            };
            match me {
                Ok(bot) => {
                    if inner.store.telegram_bot().ok().flatten().is_some_and(|known| known.id != bot.id) {
                        self.mark_unauthorized();
                        return;
                    }
                    if let Err(e) = inner.store.set_telegram_bot(&bot) {
                        tracing::warn!(error = %e, "cannot store the Telegram bot identity");
                    }
                }
                Err(e) => {
                    if self.poll_error(e, &token, &mut backoff, &mut cancel).await {
                        continue 'connect;
                    }
                    return;
                }
            }
            let commands = self.texts().commands();
            tokio::select! {
                r = api.set_commands(&token, &commands) => {
                    if let Err(e) = r {
                        tracing::debug!(error = %e, "cannot set the bot commands");
                    }
                }
                _ = cancelled(&mut cancel) => return,
            }
            // 2. Drain (not live), then 3. long poll.
            let mut drained = false;
            let mut previous_return: Option<Instant> = None;
            loop {
                let offset = inner.store.telegram_offset().ok().flatten();
                let timeout = if drained { cfg.poll_timeout_secs } else { 0 };
                let polled = tokio::select! {
                    r = api.get_updates(&token, offset, timeout) => r,
                    _ = cancelled(&mut cancel) => return,
                };
                let batch = match polled {
                    Ok(b) => b,
                    Err(e) => {
                        if self.poll_error(e, &token, &mut backoff, &mut cancel).await {
                            continue 'connect;
                        }
                        return;
                    }
                };
                let returned = Instant::now();
                let live = drained && previous_return.is_some_and(|p| returned.duration_since(p) <= cfg.live_window);
                previous_return = Some(returned);
                backoff = cfg.backoff_min;
                let connection = self.connection();
                // After a conflict the quick drain call proves nothing: with two programs on
                // one token Telegram ends whichever long poll is older, so ours succeeds for a
                // moment at every retry. Only a long poll that was left alone means the bot is
                // ours again; until then the state stays `conflict` (no flapping, no storm of
                // rewritten messages).
                let on_probation = matches!(connection, Some(TelegramConnection::Conflict { .. })) && timeout == 0;
                if !matches!(connection, Some(TelegramConnection::Online { .. })) && !on_probation {
                    let renew = std::mem::take(&mut lock(&inner.state).renew_nonces);
                    if renew {
                        // The token was used elsewhere: every button already sent stops working.
                        match inner.store.regenerate_telegram_nonces(new_nonce) {
                            Ok(n) => tracing::info!(nonces = n, "Telegram approval buttons renewed after a conflict"),
                            Err(e) => tracing::warn!(error = %e, "cannot renew the Telegram approval buttons"),
                        }
                    }
                    self.set_connection(Some(TelegramConnection::Online { since: now() }));
                    self.wake_reconcile();
                }
                let full = batch.len() >= 100;
                for update in batch {
                    if *cancel.borrow() {
                        return;
                    }
                    let next = update.update_id + 1;
                    self.handle_update(update, live).await;
                    if let Err(e) = inner.store.set_telegram_offset(next) {
                        tracing::warn!(error = %e, "cannot save the Telegram offset");
                    }
                }
                if !drained && !full {
                    drained = true;
                }
            }
        }
    }

    async fn reconcile_loop(self, mut cancel: watch::Receiver<bool>) {
        let inner = self.inner.clone();
        let mut events = inner.events.subscribe();
        let mut tick = tokio::time::interval(inner.cfg.tick);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = cancelled(&mut cancel) => return,
                _ = tick.tick() => {}
                _ = inner.wake.notified() => {}
                event = events.recv() => match event {
                    Ok(AppEvent::QueueChanged(_)) => {
                        if !sleep_or_stop(inner.cfg.debounce, &mut cancel).await {
                            return;
                        }
                        // One pass covers every change that arrived meanwhile.
                        events = events.resubscribe();
                    }
                    Ok(AppEvent::SettingsChanged(_)) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Ok(_) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                },
            }
            if matches!(self.connection(), Some(TelegramConnection::Online { .. })) {
                tokio::select! {
                    _ = self.reconcile() => {}
                    _ = cancelled(&mut cancel) => return,
                }
            }
        }
    }

    /// How many approval messages may still be sent to this approver now (see `card_window`).
    pub(crate) fn card_slots(&self, approver_id: &str) -> usize {
        let cfg = &self.inner.cfg;
        let mut st = lock(&self.inner.state);
        let now = Instant::now();
        let sent = st.sent_cards.entry(approver_id.to_owned()).or_default();
        while sent.front().is_some_and(|t| now.duration_since(*t) >= cfg.card_window) {
            sent.pop_front();
        }
        cfg.cards_per_window.saturating_sub(sent.len())
    }

    pub(crate) fn card_sent(&self, approver_id: &str) {
        lock(&self.inner.state).sent_cards.entry(approver_id.to_owned()).or_default().push_back(Instant::now());
    }

    /// Asks for a reconciliation when the oldest message of the window stops counting: what was
    /// held back leaves then, without waiting for the periodic pass.
    pub(crate) fn wake_when_a_slot_frees(&self, approver_id: &str) {
        let wait = {
            let mut st = lock(&self.inner.state);
            let Some(oldest) = st.sent_cards.get(approver_id).and_then(|q| q.front().copied()) else { return };
            if std::mem::replace(&mut st.wake_scheduled, true) {
                return;
            }
            (oldest + self.inner.cfg.card_window).saturating_duration_since(Instant::now())
        };
        let svc = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(wait + Duration::from_millis(10)).await;
            lock(&svc.inner.state).wake_scheduled = false;
            svc.wake_reconcile();
        });
    }

    /// `true` at most once per minute and approver: whether to tell them that a command
    /// arrived too late to be run.
    pub(crate) fn stale_reply_due(&self, approver_id: &str) -> bool {
        let mut st = lock(&self.inner.state);
        let now = Instant::now();
        let due = st.stale_replies.get(approver_id).is_none_or(|t| now.duration_since(*t) >= Duration::from_secs(60));
        if due {
            st.stale_replies.insert(approver_id.to_owned(), now);
        }
        due
    }

    pub(crate) fn link_linked(&self, approver: &TelegramApprover) {
        self.inner.events.publish(AppEvent::TelegramLinked(approver.clone()));
        self.publish_status();
    }
}

/// A name that goes into an activity row: no control characters.
fn html_free(s: &str) -> String {
    flusso_core::telegram::clean_label(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_shape() {
        assert!(plausible_token("123456789:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw"));
        for bad in ["", "abc", "123456789", "123456789:short", "12x456789:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw"] {
            assert!(!plausible_token(bad), "{bad}");
        }
        assert!(!plausible_token("123456789:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw/../x"));
    }

    #[test]
    fn jitter_stays_within_twenty_percent() {
        for _ in 0..200 {
            let d = jitter(Duration::from_secs(10));
            assert!(d >= Duration::from_secs(8) && d <= Duration::from_secs(12), "{d:?}");
        }
    }
}
