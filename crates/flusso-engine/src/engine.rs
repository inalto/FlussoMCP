//! The [`Engine`] facade shared by the MCP server and the desktop shell: catalog, the approval
//! flow (DESIGN section 5), queue decisions, execution, events, server lifecycle and
//! housekeeping.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, RwLockReadGuard, Weak};
use std::time::{Duration, Instant};

use flusso_core::backend::{NoopSecretSink, SecretSink, StorageCtx};
use flusso_core::models::{
    Action, ActionArgsUpdate, ActionDraftPreview, ActionFilter, ActionStatus, ActivityKind, ApiKey, AutoApprove,
    AutoApproveDuration, AutoRule, BulkFailure, BulkResult, ConnectionTestResult, DecidedBy, Decider, Folder,
    GuidelinesPreview, KeyApproval, MailAccount, NewAction, NewActivity, RuleFromAction, RuleFromActionResult,
    ServerInfo, ServerState, ServerStatus, Settings, ToolApproval, ToolInfo, ToolKind, ToolSettingsPatch,
    folder_secret_ref, mail_secret_ref,
};
use flusso_core::{
    AppEvent, CoreError, EventBus, MailBackend, Result, SecretVault, StorageBackend, Store, TelegramApi,
    VaultSecretSink, Zeroizing, now,
};
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::access::{self, Availability, CallContext, ToolView};
use crate::catalog::{self, ToolDef};
use crate::describe::{self, approver_label, truncate};
use crate::error::ToolError;
use crate::preview::{Prepared, ResourceRef};
use crate::server::ServerHandle;

/// How often the housekeeping task runs.
pub const HOUSEKEEPING_INTERVAL: Duration = Duration::from_secs(30);
/// Activity rows older than this are purged.
pub const ACTIVITY_RETENTION_DAYS: i64 = 90;
/// Longest a `tools/call` waits for an approval before answering "pending". MCP clients
/// commonly abort a request after about 60 s and some retry it, which would queue the action
/// a second time; past this the AI is told to poll `flusso_action_status` instead.
pub const MAX_CALL_WAIT: Duration = Duration::from_secs(45);
/// Id of transient accounts / folders built from a form (`to_unsaved_*`).
const UNSAVED_ID: &str = "unsaved";
/// Max characters of an error stored on an action / activity row.
const ERROR_MAX_CHARS: usize = 2000;
/// Refusal of an approval while [`Engine::hold_approvals`] is on (translated by the shell).
pub const APPROVALS_HELD: &str = "an update is being installed: approvals are paused until the app restarts";
/// Stored Telegram messages kept per chat, whatever their age.
pub const TELEGRAM_MAX_MESSAGES_PER_CHAT: u32 = 1000;
/// Records of closed approval messages are kept this long.
pub const TELEGRAM_NOTICE_RETENTION_DAYS: i64 = 7;

/// Result of a tool call as given to the MCP client.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolResult {
    pub is_error: bool,
    /// Always a JSON object (`structuredContent`).
    pub structured: Value,
    /// `content[0].text`: readable JSON, or the message for plain errors.
    pub text: String,
}

impl ToolResult {
    pub fn ok(value: Value) -> Self {
        let structured = if value.is_object() { value } else { json!({ "result": value }) };
        let text = serde_json::to_string_pretty(&structured).unwrap_or_else(|_| structured.to_string());
        Self { is_error: false, structured, text }
    }

    pub fn error(e: &ToolError) -> Self {
        let message = e.to_string();
        Self { is_error: true, structured: json!({"error": {"code": e.code(), "message": message}}), text: message }
    }

    /// Result describing an action's state (call outcome or `flusso_action_status`).
    pub fn from_action(a: &Action, as_error_when_unsuccessful: bool) -> Self {
        let structured = action_status_json(a);
        let text = serde_json::to_string_pretty(&structured).unwrap_or_else(|_| structured.to_string());
        let unsuccessful = matches!(
            a.status,
            ActionStatus::Failed | ActionStatus::Rejected | ActionStatus::Expired | ActionStatus::Cancelled
        );
        Self { is_error: as_error_when_unsuccessful && unsuccessful, structured, text }
    }
}

/// JSON description of an action for the AI.
pub fn action_status_json(a: &Action) -> Value {
    let modified = a.original_args.is_some();
    let message = match a.status {
        ActionStatus::Pending => format!(
            "Waiting for the user's approval. Do NOT call the tool again for this action: check later with \
             flusso_action_status (action_id {}).",
            a.id
        ),
        ActionStatus::Approved | ActionStatus::Executing => {
            "Approved and being executed. Check the outcome later with flusso_action_status.".to_owned()
        }
        ActionStatus::Done => {
            let mut m = match &a.decided_by {
                Some(DecidedBy::User | DecidedBy::Telegram(_)) | None => {
                    "Approved by the user and executed.".to_owned()
                }
                Some(_) => "Approved automatically and executed.".to_owned(),
            };
            if modified {
                m.push_str(
                    " The user modified the arguments before approving: `final_arguments` shows what was executed.",
                );
            }
            m
        }
        ActionStatus::Failed => {
            format!("The action was approved but failed: {}", a.error.as_deref().unwrap_or("unknown error"))
        }
        ActionStatus::Rejected => match a.decision_note.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            Some(note) => format!("The user rejected this action. Reason: {note}. Do not retry it unchanged."),
            None => "The user rejected this action. Do not retry it unchanged; ask the user if unsure.".to_owned(),
        },
        ActionStatus::Expired => "Nobody approved the action before it expired: it was not executed.".to_owned(),
        ActionStatus::Cancelled => "The action was cancelled and not executed.".to_owned(),
    };
    let mut v = json!({
        "action_id": a.id,
        "tool": a.tool,
        "status": a.status,
        "summary": a.summary,
        "created_at": a.created_at,
        "message": message,
    });
    let obj = v.as_object_mut().expect("json object");
    if let Some(d) = &a.decided_by {
        // The approver's internal id is of no use to the AI.
        let by = if matches!(d, DecidedBy::Telegram(_)) { json!("telegram") } else { json!(d) };
        obj.insert("decided_by".into(), by);
        obj.insert("decided_at".into(), json!(a.decided_at));
    }
    if let Some(n) = a.decision_note.as_deref().filter(|n| !n.trim().is_empty()) {
        obj.insert("user_note".into(), json!(n));
    }
    if a.status == ActionStatus::Pending {
        obj.insert("expires_at".into(), json!(a.expires_at));
    }
    if let Some(r) = &a.result {
        obj.insert("result".into(), r.clone());
    }
    if let Some(e) = &a.error {
        obj.insert("error".into(), json!(e));
    }
    if modified {
        obj.insert("arguments_modified_by_user".into(), json!(true));
        obj.insert("final_arguments".into(), a.args.clone());
    }
    v
}

/// Protocol-level failure of a tool call (as opposed to a tool error result).
#[derive(Debug, thiserror::Error)]
pub enum CallError {
    /// Unknown tool or not visible to the key: JSON-RPC `-32602`.
    #[error("unknown tool: {0}")]
    UnknownTool(String),
    #[error(transparent)]
    Internal(#[from] CoreError),
}

/// Pure decision of step 3: `Some` = decided automatically, `None` = ask the user.
/// `rule` is consulted lazily (only when it matters).
pub fn decide(
    key_approval: KeyApproval,
    auto_all_active: bool,
    tool_approval: ToolApproval,
    rule: impl FnOnce() -> Result<Option<AutoRule>>,
) -> Result<Option<DecidedBy>> {
    Ok(match key_approval {
        KeyApproval::AutoApprove => Some(DecidedBy::Key),
        KeyApproval::AlwaysAsk => None,
        KeyApproval::Inherit if auto_all_active || tool_approval == ToolApproval::Auto => Some(DecidedBy::Auto),
        KeyApproval::Inherit => rule()?.map(|r| DecidedBy::Rule(r.id)),
    })
}

/// A folder with its decrypted credential, ready to build a [`StorageCtx`].
pub(crate) struct FolderHandle {
    folder: Folder,
    secret: Option<Zeroizing<String>>,
    sink: Box<dyn SecretSink>,
}

impl FolderHandle {
    pub(crate) fn ctx(&self) -> StorageCtx<'_> {
        StorageCtx {
            folder: &self.folder,
            secret: self.secret.as_ref().map(|s| s.as_str()),
            secret_sink: self.sink.as_ref(),
        }
    }
}

struct Lifecycle {
    server: Option<ServerHandle>,
    housekeeping: Option<JoinHandle<()>>,
}

pub(crate) struct Inner {
    pub(crate) store: Store,
    pub(crate) vault: SecretVault,
    pub(crate) mail: Arc<dyn MailBackend>,
    pub(crate) storage: Arc<dyn StorageBackend>,
    pub(crate) events: EventBus,
    /// Telegram client, set by the shell (`None` = `telegram_send_message` cannot run).
    telegram: RwLock<Option<Arc<dyn TelegramApi>>>,
    waiters: Mutex<HashMap<String, watch::Sender<bool>>>,
    status: Mutex<ServerStatus>,
    lifecycle: tokio::sync::Mutex<Lifecycle>,
    initialized: AtomicBool,
    /// Rate limit of the `auth` activity rows: when the last one was written and how many
    /// failures were not logged since (a client hammering with bad keys must not grow the
    /// database by one row per request).
    auth_log: Mutex<(Option<Instant>, u64)>,
    /// `true` while an update is being installed: no action may become approved (by the user or
    /// automatically), so nothing starts executing right before the restart. The lock is held
    /// (read) across the check and the state change of every approval, so once
    /// [`Engine::hold_approvals`] returns no approval is half-way through.
    approval_hold: RwLock<bool>,
}

/// At most one `auth` failure row per this interval (the others are counted in the next one).
const AUTH_LOG_INTERVAL: Duration = Duration::from_secs(10);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn read_lock<T>(m: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    m.read().unwrap_or_else(|e| e.into_inner())
}

impl Inner {
    pub(crate) fn telegram(&self) -> Option<Arc<dyn TelegramApi>> {
        read_lock(&self.telegram).clone()
    }

    pub(crate) fn mail_secret(&self, account: &MailAccount) -> std::result::Result<Zeroizing<String>, ToolError> {
        let stored = match &account.secret_ref {
            Some(r) => self.vault.get(r)?,
            None => self.vault.get(&mail_secret_ref(&account.id))?,
        };
        Ok(stored.unwrap_or_else(|| Zeroizing::new(String::new())))
    }

    pub(crate) fn folder_handle(&self, folder: &Folder) -> std::result::Result<FolderHandle, ToolError> {
        // Unsaved folders (connection tests of a form) have no vault slot: refreshed
        // credentials are dropped instead of being stored under a bogus reference.
        if folder.id == UNSAVED_ID {
            return Ok(FolderHandle { folder: folder.clone(), secret: None, sink: Box::new(NoopSecretSink) });
        }
        let secret_ref = folder.secret_ref.clone().unwrap_or_else(|| folder_secret_ref(&folder.id));
        let secret = self.vault.get(&secret_ref)?;
        let sink: VaultSecretSink = self.vault.sink(folder_secret_ref(&folder.id));
        Ok(FolderHandle { folder: folder.clone(), secret, sink: Box::new(sink) })
    }

    fn publish_queue(&self) {
        match self.store.action_counts() {
            Ok(c) => self.events.publish(AppEvent::QueueChanged(c)),
            Err(e) => tracing::warn!(error = %e, "cannot read queue counts"),
        }
    }

    fn log(&self, entry: NewActivity) {
        match self.store.insert_activity(&entry) {
            Ok(e) => self.events.publish(AppEvent::ActivityAdded(e)),
            Err(e) => tracing::warn!(error = %e, "cannot write activity"),
        }
    }

    fn log_system(&self, summary: impl Into<String>, action_id: Option<String>) {
        self.log_system_as(summary, action_id, None);
    }

    /// A `system` row, attributed to who caused it when that was not the user at the app.
    fn log_system_as(&self, summary: impl Into<String>, action_id: Option<String>, who: Option<&Decider>) {
        self.log(NewActivity {
            action_id,
            origin: who.and_then(Decider::origin),
            actor: who.and_then(|w| w.name.clone()),
            ..NewActivity::system(truncate(&summary.into(), describe::SUMMARY_MAX_CHARS))
        });
    }

    fn subscribe(&self, id: &str) -> watch::Receiver<bool> {
        lock(&self.waiters).entry(id.to_owned()).or_insert_with(|| watch::channel(false).0).subscribe()
    }

    /// Drops the notifier of an action when nobody else waits on it (after a timeout).
    fn release(&self, id: &str, rx: watch::Receiver<bool>) {
        let mut map = lock(&self.waiters);
        if map.get(id).is_some_and(|tx| tx.receiver_count() <= 1) {
            map.remove(id);
        }
        drop(rx);
    }

    /// Wakes every call waiting on this action (it reached a final state).
    pub(crate) fn notify_final(&self, id: &str) {
        if let Some(tx) = lock(&self.waiters).remove(id) {
            tx.send_replace(true);
        }
    }
}

/// Engine facade. Cheap to clone.
#[derive(Clone)]
pub struct Engine {
    pub(crate) inner: Arc<Inner>,
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine").field("status", &self.status()).finish_non_exhaustive()
    }
}

fn duration_ms(started: Instant) -> Option<u64> {
    Some(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX))
}

fn bind_host(bind_lan: bool) -> IpAddr {
    if bind_lan { IpAddr::V4(Ipv4Addr::UNSPECIFIED) } else { IpAddr::V4(Ipv4Addr::LOCALHOST) }
}

fn local_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/mcp")
}

/// Primary LAN address of this machine (no packet is sent: a UDP "connect" only picks a route).
fn lan_ip() -> Option<IpAddr> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}

impl Engine {
    pub fn new(
        store: Store,
        vault: SecretVault,
        mail: Arc<dyn MailBackend>,
        storage: Arc<dyn StorageBackend>,
        events: EventBus,
    ) -> Self {
        let settings = store.get_settings().unwrap_or_default();
        let port = settings.server.port;
        let status = ServerStatus {
            state: ServerState::Stopped,
            paused: settings.server.paused,
            host: bind_host(settings.server.bind_lan).to_string(),
            port,
            url: local_url(port),
            error: None,
            started_at: None,
        };
        if let Err(e) = store.ensure_tools_registered(&catalog::registrations()) {
            tracing::warn!(error = %e, "cannot register the tool catalog");
        }
        Self {
            inner: Arc::new(Inner {
                store,
                vault,
                mail,
                storage,
                events,
                telegram: RwLock::new(None),
                waiters: Mutex::new(HashMap::new()),
                status: Mutex::new(status),
                lifecycle: tokio::sync::Mutex::new(Lifecycle { server: None, housekeeping: None }),
                initialized: AtomicBool::new(false),
                auth_log: Mutex::new((None, 0)),
                approval_hold: RwLock::new(false),
            }),
        }
    }

    pub fn store(&self) -> &Store {
        &self.inner.store
    }

    pub fn events(&self) -> &EventBus {
        &self.inner.events
    }

    /// Gives the engine the Telegram client used by `telegram_send_message` (the same instance
    /// the polling service uses, so both share one send pacing). Without it the tool fails with
    /// "the Telegram bot is not connected".
    pub fn set_telegram(&self, api: Arc<dyn TelegramApi>) {
        *self.inner.telegram.write().unwrap_or_else(|e| e.into_inner()) = Some(api);
    }

    /// Writes an activity row and publishes it (for the shell and the Telegram service, which
    /// have no other way to reach the log).
    pub fn log_activity(&self, entry: NewActivity) {
        self.inner.log(entry);
    }

    /// Turns the approval hold on or off (on while an update is being installed). While on,
    /// the user's approvals are refused with [`APPROVALS_HELD`] and calls that would be
    /// approved automatically (key, tool policy, auto-approve window, rules) wait in the queue
    /// instead. Returns once no approval is in progress: after `hold_approvals(true)` the
    /// counts of approved / executing actions can only go down.
    pub fn hold_approvals(&self, on: bool) {
        *self.inner.approval_hold.write().unwrap_or_else(|e| e.into_inner()) = on;
    }

    /// Whether [`Engine::hold_approvals`] is on.
    pub fn approvals_held(&self) -> bool {
        *read_lock(&self.inner.approval_hold)
    }

    // ------------------------------------------------------------------------------ lifecycle

    /// First start: recovers interrupted actions, registers tools, starts housekeeping; then
    /// binds the MCP server as configured (`127.0.0.1` or `0.0.0.0` when `bind_lan`).
    /// A bind failure (e.g. port in use) is returned as an error and also reflected in the
    /// status (`state = error`) published to the UI.
    pub async fn start(&self) -> Result<ServerStatus> {
        let settings = self.inner.store.get_settings()?;
        let addr = SocketAddr::new(bind_host(settings.server.bind_lan), settings.server.port);
        self.start_at(addr).await
    }

    /// Like [`Engine::start`] with an explicit address (port `0` picks a free port: tests,
    /// portable setups). The status reports the actual bound port.
    pub async fn start_at(&self, addr: SocketAddr) -> Result<ServerStatus> {
        self.initialize()?;
        let mut life = self.inner.lifecycle.lock().await;
        if life.housekeeping.is_none() {
            life.housekeeping = Some(self.spawn_housekeeping());
        }
        if let Some(old) = life.server.take() {
            old.shutdown().await;
        }
        self.set_status(|s| {
            s.state = ServerState::Starting;
            s.error = None;
        });
        match crate::server::serve(self.clone(), addr).await {
            Ok(handle) => {
                let bound = handle.local_addr();
                life.server = Some(handle);
                let paused = self.inner.store.get_settings().map(|s| s.server.paused).unwrap_or(false);
                let st = self.set_status(|s| {
                    s.state = ServerState::Running;
                    s.paused = paused;
                    s.host = bound.ip().to_string();
                    s.port = bound.port();
                    s.url = local_url(bound.port());
                    s.error = None;
                    s.started_at = Some(now());
                });
                tracing::info!(addr = %bound, "MCP server listening");
                self.inner.log_system(format!("Server MCP avviato su {bound}"), None);
                Ok(st)
            }
            Err(e) => {
                let msg = e.to_string();
                self.set_status(|s| {
                    s.state = ServerState::Error;
                    s.host = addr.ip().to_string();
                    s.port = addr.port();
                    s.url = local_url(addr.port());
                    s.error = Some(msg.clone());
                    s.started_at = None;
                });
                tracing::error!(error = %msg, "MCP server failed to start");
                Err(e)
            }
        }
    }

    /// Stops the MCP server (graceful, bounded) and the housekeeping task.
    pub async fn stop(&self) {
        let mut life = self.inner.lifecycle.lock().await;
        if let Some(h) = life.server.take() {
            h.shutdown().await;
            self.inner.log_system("Server MCP fermato", None);
        }
        if let Some(h) = life.housekeeping.take() {
            h.abort();
        }
        drop(life);
        self.set_status(|s| {
            s.state = ServerState::Stopped;
            s.started_at = None;
        });
    }

    /// Re-binds after a port / `bind_lan` change (housekeeping keeps running).
    pub async fn restart(&self) -> Result<ServerStatus> {
        {
            let mut life = self.inner.lifecycle.lock().await;
            if let Some(h) = life.server.take() {
                h.shutdown().await;
            }
        }
        self.start().await
    }

    pub fn status(&self) -> ServerStatus {
        lock(&self.inner.status).clone()
    }

    fn set_status(&self, f: impl FnOnce(&mut ServerStatus)) -> ServerStatus {
        let st = {
            let mut s = lock(&self.inner.status);
            f(&mut s);
            s.clone()
        };
        self.inner.events.publish(AppEvent::ServerStatus(st.clone()));
        st
    }

    /// Endpoints for the connection screen (`bridge_path` is filled by the shell).
    pub fn server_info(&self) -> ServerInfo {
        let status = self.status();
        let settings = self.inner.store.get_settings().unwrap_or_default();
        let port = if status.state == ServerState::Running { status.port } else { settings.server.port };
        let lan_urls = if settings.server.bind_lan {
            lan_ip().map(|ip| vec![format!("http://{ip}:{port}/mcp")]).unwrap_or_default()
        } else {
            Vec::new()
        };
        ServerInfo {
            status,
            mcp_url: local_url(port),
            health_url: format!("http://127.0.0.1:{port}/health"),
            lan_urls,
            bridge_path: None,
        }
    }

    /// Pause = keep listening but refuse tool calls.
    pub fn set_paused(&self, paused: bool) -> Result<ServerStatus> {
        self.set_paused_as(paused, None)
    }

    /// [`Engine::set_paused`] on behalf of somebody else than the user at the app (an approver
    /// from Telegram): the activity row says who.
    pub fn set_paused_as(&self, paused: bool, who: Option<&Decider>) -> Result<ServerStatus> {
        let settings = self.inner.store.set_server_paused(paused)?;
        self.inner.events.publish(AppEvent::SettingsChanged(settings));
        let mut summary = if paused { "Server MCP in pausa" } else { "Server MCP ripreso" }.to_owned();
        if let Some(label) = who.and_then(via_label) {
            summary.push_str(&format!(" (da {label})"));
        }
        self.inner.log_system_as(summary, None, who);
        Ok(self.set_status(|s| s.paused = paused))
    }

    pub fn set_auto_approve(&self, duration: AutoApproveDuration) -> Result<Settings> {
        let value = duration.resolve(now());
        let settings = self.inner.store.set_auto_approve(value)?;
        self.inner.events.publish(AppEvent::SettingsChanged(settings.clone()));
        let label = match duration {
            AutoApproveDuration::Off => "Auto-approvazione disattivata".to_owned(),
            AutoApproveDuration::Minutes15 => "Auto-approvazione attiva per 15 minuti".to_owned(),
            AutoApproveDuration::Hour1 => "Auto-approvazione attiva per 1 ora".to_owned(),
            AutoApproveDuration::Forever => "Auto-approvazione attiva finché non viene spenta".to_owned(),
        };
        self.inner.log_system(label, None);
        Ok(settings)
    }

    pub fn publish_queue_changed(&self) {
        self.inner.publish_queue();
    }

    /// Revokes an API key; its pending actions are cancelled (by the store) and their waiters
    /// and the queue are told at once.
    pub fn revoke_api_key(&self, id: &str) -> Result<ApiKey> {
        let pending = self.pending_of_key(id)?;
        let key = self.inner.store.revoke_api_key(id)?;
        self.after_key_removed(&pending);
        Ok(key)
    }

    /// Deletes an API key; like [`Engine::revoke_api_key`] for its pending actions.
    pub fn delete_api_key(&self, id: &str) -> Result<()> {
        let pending = self.pending_of_key(id)?;
        self.inner.store.delete_api_key(id)?;
        self.after_key_removed(&pending);
        Ok(())
    }

    fn pending_of_key(&self, id: &str) -> Result<Vec<String>> {
        let page = self.inner.store.list_actions(&ActionFilter {
            statuses: vec![ActionStatus::Pending],
            api_key_id: Some(id.to_owned()),
            limit: Some(1000),
            ..Default::default()
        })?;
        Ok(page.items.into_iter().map(|a| a.id).collect())
    }

    fn after_key_removed(&self, pending: &[String]) {
        for id in pending {
            self.inner.notify_final(id);
        }
        if !pending.is_empty() {
            self.inner.log_system(
                format!("{} azioni in attesa annullate: chiave API revocata o eliminata", pending.len()),
                None,
            );
        }
        self.inner.publish_queue();
    }

    fn initialize(&self) -> Result<()> {
        if self.inner.initialized.load(Ordering::SeqCst) {
            return Ok(());
        }
        self.initialize_once()?;
        // Only after success: a failed start (e.g. database busy) retries the recovery of
        // interrupted actions on the next start instead of skipping it for good.
        self.inner.initialized.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn initialize_once(&self) -> Result<()> {
        self.inner.store.ensure_tools_registered(&catalog::registrations())?;
        let stale = self.inner.store.fail_stale_actions()?;
        for id in &stale {
            self.inner.notify_final(id);
        }
        if !stale.is_empty() {
            self.inner.log_system(format!("{} azioni interrotte dal riavvio segnate come fallite", stale.len()), None);
        }
        self.run_housekeeping()?;
        Ok(())
    }

    fn spawn_housekeeping(&self) -> JoinHandle<()> {
        let weak: Weak<Inner> = Arc::downgrade(&self.inner);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(HOUSEKEEPING_INTERVAL);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            tick.tick().await; // the first tick fires immediately; initialize() already swept
            loop {
                tick.tick().await;
                let Some(inner) = weak.upgrade() else { break };
                if let Err(e) = (Engine { inner }).run_housekeeping() {
                    tracing::warn!(error = %e, "housekeeping failed");
                }
            }
        })
    }

    /// One sweep: expires overdue pending actions, ends an elapsed auto-approve window and
    /// purges old activity and finished actions. Runs every [`HOUSEKEEPING_INTERVAL`] after [`Engine::start`].
    pub fn run_housekeeping(&self) -> Result<()> {
        let inner = &self.inner;
        let expired = inner.store.expire_overdue_actions(now())?;
        for id in &expired {
            inner.notify_final(id);
            let summary = inner.store.get_action(id).map(|a| a.summary).unwrap_or_default();
            inner.log_system(format!("Azione scaduta senza decisione: {summary}"), Some(id.clone()));
        }
        if !expired.is_empty() {
            inner.publish_queue();
        }
        let settings = inner.store.get_settings()?;
        if let AutoApprove::Until(t) = settings.approval.auto_all_until
            && t <= now()
        {
            let s = inner.store.set_auto_approve(AutoApprove::Off)?;
            inner.events.publish(AppEvent::SettingsChanged(s));
            inner.log_system("Auto-approvazione terminata", None);
        }
        let marker = "internal.activity_purged_at";
        let due = match inner.store.get_setting_value(marker)? {
            Some(Value::String(s)) => {
                flusso_core::util::ts_from_sql(&s).map(|t| now() - t > chrono::Duration::hours(6)).unwrap_or(true)
            }
            _ => true,
        };
        if due {
            let cutoff = now() - chrono::Duration::days(ACTIVITY_RETENTION_DAYS);
            let n = inner.store.purge_activity_before(cutoff)?;
            // Finished actions follow the same retention (their arguments can hold whole email
            // bodies and file contents); pending / running ones are never purged.
            let m = inner.store.purge_actions_before(cutoff)?;
            // Telegram retention lives here (not in the bot service) so it holds with the bot off.
            let tg_cutoff = now() - chrono::Duration::days(i64::from(settings.telegram.retention_days));
            let t = inner.store.purge_telegram_messages(tg_cutoff, TELEGRAM_MAX_MESSAGES_PER_CHAT)?;
            let closed = now() - chrono::Duration::days(TELEGRAM_NOTICE_RETENTION_DAYS);
            inner.store.purge_closed_telegram_notices(closed)?;
            if t > 0 {
                tracing::info!(messages = t, "old Telegram messages purged");
            }
            inner.store.set_setting_value(marker, &json!(flusso_core::util::ts_to_sql(&now())))?;
            if n > 0 || m > 0 {
                tracing::info!(activity = n, actions = m, "old history purged");
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------------------ catalog

    /// The whole catalog for the Tools screen.
    pub fn tools(&self) -> Result<Vec<ToolInfo>> {
        Ok(access::load_tool_views(&self.inner.store)?.iter().map(ToolView::info).collect())
    }

    pub fn update_tool(&self, name: &str, patch: &ToolSettingsPatch) -> Result<ToolInfo> {
        let def = catalog::find(name).ok_or_else(|| CoreError::NotFound { entity: "tool", id: name.to_owned() })?;
        if def.is_system() && patch.enabled == Some(false) {
            return Err(CoreError::InvalidInput("system tools cannot be disabled".into()));
        }
        if def.kind == ToolKind::Read && patch.approval.is_some_and(|a| a != ToolApproval::Ask) {
            return Err(CoreError::InvalidInput("the approval policy applies only to executive tools".into()));
        }
        self.inner.store.update_tool_settings(name, patch)?;
        access::load_tool_views(&self.inner.store)?
            .into_iter()
            .find(|v| v.def.name == name)
            .map(|v| v.info())
            .ok_or_else(|| CoreError::NotFound { entity: "tool", id: name.to_owned() })
    }

    /// Tools a caller can list and call.
    pub fn visible_tools(&self, ctx: &CallContext) -> Result<Vec<ToolView>> {
        access::visible_tools(&self.inner.store, ctx)
    }

    /// What the Guidelines screen shows: instructions and per-tool sections for a key (or for
    /// an unrestricted key) optionally restricted to some tag ids.
    pub fn guidelines_preview(
        &self,
        api_key_id: Option<&str>,
        tag_ids: Option<&[String]>,
    ) -> Result<GuidelinesPreview> {
        let key = match api_key_id {
            Some(id) => self.inner.store.get_api_key(id)?,
            None => access::unrestricted_key(),
        };
        let ctx = CallContext::with_tag_filter(key, tag_ids.map(<[String]>::to_vec));
        crate::guidelines::preview(&self.inner.store, &ctx)
    }

    /// Verifies a bearer key; failures are logged as `auth` activity (without the key).
    pub fn authenticate(&self, bearer: Option<&str>) -> std::result::Result<ApiKey, flusso_core::AuthFailure> {
        let Some(token) = bearer.map(str::trim).filter(|t| !t.is_empty()) else {
            self.log_auth_failure("chiave mancante");
            return Err(flusso_core::AuthFailure::Malformed);
        };
        match self.inner.store.verify_api_key(token) {
            Ok(k) => Ok(k),
            Err(CoreError::Auth(f)) => {
                let why = match f {
                    flusso_core::AuthFailure::Malformed => "chiave non valida",
                    flusso_core::AuthFailure::Unknown => "chiave sconosciuta",
                    flusso_core::AuthFailure::Revoked => "chiave revocata",
                    flusso_core::AuthFailure::Expired => "chiave scaduta",
                };
                self.log_auth_failure(why);
                Err(f)
            }
            Err(e) => {
                tracing::error!(error = %e, "API key verification failed");
                self.log_auth_failure("errore interno");
                Err(flusso_core::AuthFailure::Unknown)
            }
        }
    }

    fn log_auth_failure(&self, why: &str) {
        let suppressed = {
            let mut g = lock(&self.inner.auth_log);
            let (last, skipped) = &mut *g;
            if last.is_some_and(|t| t.elapsed() < AUTH_LOG_INTERVAL) {
                *skipped += 1;
                return;
            }
            *last = Some(Instant::now());
            std::mem::take(skipped)
        };
        let mut summary = format!("Accesso MCP rifiutato: {why}");
        if suppressed > 0 {
            summary.push_str(&format!(" (e altri {suppressed} tentativi rifiutati poco prima)"));
        }
        self.inner.log(NewActivity {
            api_key_id: None,
            api_key_name: None,
            kind: ActivityKind::Auth,
            tool: None,
            summary,
            ok: false,
            error: Some(why.to_owned()),
            duration_ms: None,
            action_id: None,
            origin: None,
            actor: None,
        });
    }

    // ------------------------------------------------------------------------------ tool calls

    /// Runs a tool call for an authenticated key (the full flow of DESIGN section 5).
    pub async fn call_tool(
        &self,
        ctx: &CallContext,
        name: &str,
        args: Value,
    ) -> std::result::Result<ToolResult, CallError> {
        let started = Instant::now();
        let args = if args.is_null() { json!({}) } else { args };
        let def = catalog::find(name).ok_or_else(|| CallError::UnknownTool(name.to_owned()))?;
        let view = access::load_tool_views(&self.inner.store)?
            .into_iter()
            .find(|v| v.def.name == name)
            .ok_or_else(|| CallError::UnknownTool(name.to_owned()))?;
        let kind = if def.is_execute() { ActivityKind::Execute } else { ActivityKind::Read };
        let availability = access::availability(&view, ctx);
        if availability == Availability::Hidden {
            self.log_call(ctx, def, kind, &args, Err("tool not available to this API key"), started, None);
            return Err(CallError::UnknownTool(name.to_owned()));
        }
        if self.inner.store.get_settings()?.server.paused {
            let e = ToolError::Paused;
            self.log_call(ctx, def, kind, &args, Err(&e.to_string()), started, None);
            return Ok(ToolResult::error(&e));
        }
        if let Some(msg) = availability.denial_message(name) {
            let e = ToolError::denied(msg);
            self.log_call(ctx, def, kind, &args, Err(&e.to_string()), started, None);
            return Ok(ToolResult::error(&e));
        }
        if def.is_execute() {
            return self.call_execute(ctx, def, &view, args, started).await;
        }
        let outcome = self.run_read(ctx, def, &args).await;
        match outcome {
            Ok(v) => {
                self.log_call(ctx, def, kind, &args, Ok(()), started, None);
                Ok(ToolResult::ok(v))
            }
            Err(ToolError::Core(e)) => {
                self.log_call(ctx, def, kind, &args, Err(&e.to_string()), started, None);
                Err(CallError::Internal(e))
            }
            Err(e) => {
                self.log_call(ctx, def, kind, &args, Err(&e.to_string()), started, None);
                Ok(ToolResult::error(&e))
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn log_call(
        &self,
        ctx: &CallContext,
        def: &ToolDef,
        kind: ActivityKind,
        args: &Value,
        outcome: std::result::Result<(), &str>,
        started: Instant,
        action_id: Option<String>,
    ) {
        self.log_call_summary(ctx, def, kind, describe::call_summary(def.name, args), outcome, started, action_id);
    }

    #[allow(clippy::too_many_arguments)]
    fn log_call_summary(
        &self,
        ctx: &CallContext,
        def: &ToolDef,
        kind: ActivityKind,
        summary: String,
        outcome: std::result::Result<(), &str>,
        started: Instant,
        action_id: Option<String>,
    ) {
        self.inner.log(NewActivity {
            api_key_id: Some(ctx.key.id.clone()),
            api_key_name: Some(ctx.key.name.clone()),
            kind,
            tool: Some(def.name.to_owned()),
            summary: truncate(&summary, describe::SUMMARY_MAX_CHARS),
            ok: outcome.is_ok(),
            error: outcome.err().map(|e| truncate(e, ERROR_MAX_CHARS)),
            duration_ms: duration_ms(started),
            action_id,
            origin: None,
            actor: None,
        });
    }

    async fn call_execute(
        &self,
        ctx: &CallContext,
        def: &'static ToolDef,
        view: &ToolView,
        args: Value,
        started: Instant,
    ) -> std::result::Result<ToolResult, CallError> {
        let key = &ctx.key;
        let prepared = match self.inner.prepare(key, def.name, &args).await {
            Ok(p) => p,
            Err(ToolError::Core(e)) => {
                self.log_call(ctx, def, ActivityKind::Execute, &args, Err(&e.to_string()), started, None);
                return Err(CallError::Internal(e));
            }
            Err(e) => {
                self.log_call(ctx, def, ActivityKind::Execute, &args, Err(&e.to_string()), started, None);
                return Ok(ToolResult::error(&e));
            }
        };
        let settings = self.inner.store.get_settings()?;
        let Prepared { summary, preview, resource } = prepared;
        let (decision, action) = {
            // While an update installs nothing is approved automatically: the action waits in
            // the queue (and survives the restart). Held across the insert, see `approval_hold`.
            let held = read_lock(&self.inner.approval_hold);
            let decision = if *held {
                None
            } else {
                decide(
                    key.scopes.approval,
                    settings.approval.auto_all_until.is_active(now()),
                    view.settings.approval,
                    || {
                        self.inner.store.find_matching_rule(
                            def.name,
                            Some(&key.id),
                            resource.as_ref().map(|r| r.kind),
                            resource.as_ref().map(|r| r.id.as_str()),
                        )
                    },
                )?
            };
            let expires_at =
                decision.is_none().then(|| now() + chrono::Duration::hours(i64::from(settings.approval.expire_hours)));
            let action = self.inner.store.insert_action(&NewAction {
                api_key_id: Some(key.id.clone()),
                api_key_name: Some(key.name.clone()),
                tool: def.name.to_owned(),
                args,
                summary: summary.clone(),
                preview,
                resource_kind: resource.as_ref().map(|r| r.kind),
                resource_id: resource.as_ref().map(|r| r.id.clone()),
                resource_label: resource.as_ref().map(|r| r.label.clone()),
                expires_at,
                decision: decision.clone(),
            })?;
            (decision, action)
        };
        self.inner.publish_queue();
        match decision {
            Some(d) => {
                if let DecidedBy::Rule(rule_id) = &d
                    && let Err(e) = self.inner.store.record_rule_hit(rule_id)
                {
                    tracing::warn!(error = %e, "cannot record rule hit");
                }
                let done = self.execute_spawned(&action.id).await?;
                Ok(ToolResult::from_action(&done, true))
            }
            None => {
                self.log_call_summary(
                    ctx,
                    def,
                    ActivityKind::Execute,
                    format!("In attesa di approvazione: {summary}"),
                    Ok(()),
                    started,
                    Some(action.id.clone()),
                );
                let wait = Duration::from_secs(u64::from(settings.approval.wait_seconds)).min(MAX_CALL_WAIT);
                let a = self.wait_for_final(&action.id, wait).await?;
                Ok(ToolResult::from_action(&a, true))
            }
        }
    }

    /// Waits (no polling) until the action reaches a final state or `wait` elapses, then
    /// returns its current state. Dropping the future does not affect the action.
    pub async fn wait_for_final(&self, id: &str, wait: Duration) -> Result<Action> {
        let mut rx = self.inner.subscribe(id);
        let mut current = self.inner.store.get_action(id);
        if current.as_ref().is_ok_and(|a| !a.status.is_final()) && !wait.is_zero() {
            let _ = tokio::time::timeout(wait, rx.wait_for(|done| *done)).await;
            current = self.inner.store.get_action(id);
        }
        if current.as_ref().is_ok_and(|a| a.status.is_final()) {
            drop(rx);
            self.inner.notify_final(id); // idempotent; also removes a notifier created after the fact
        } else {
            self.inner.release(id, rx);
        }
        current
    }

    /// Executes an approved action in its own task (so a dropped caller cannot interrupt it)
    /// and returns the final state.
    async fn execute_spawned(&self, id: &str) -> Result<Action> {
        let engine = self.clone();
        let owned = id.to_owned();
        match tokio::spawn(async move { engine.execute_now(&owned).await }).await {
            Ok(r) => r,
            Err(join) => {
                tracing::error!(error = %join, action = id, "execution task failed");
                let _ = self.inner.store.complete_action(id, Err("internal error: the execution task stopped"));
                self.inner.publish_queue();
                self.inner.notify_final(id);
                self.inner.store.get_action(id)
            }
        }
    }

    /// `approved -> executing -> done | failed`. Only the caller that wins the atomic
    /// transition runs the tool; the result is persisted before waiters are woken.
    async fn execute_now(&self, id: &str) -> Result<Action> {
        let inner = &self.inner;
        if !inner.store.mark_action_executing(id)? {
            return inner.store.get_action(id);
        }
        inner.publish_queue();
        let action = inner.store.get_action(id)?;
        let started = Instant::now();
        let outcome = self.run_execute(&action).await;
        let error_text = outcome.as_ref().err().map(|e| truncate(&e.to_string(), ERROR_MAX_CHARS));
        let persisted = match &outcome {
            Ok(v) => inner.store.complete_action(id, Ok(v)),
            Err(_) => inner.store.complete_action(id, Err(error_text.as_deref().unwrap_or("error"))),
        };
        if let Err(e) = persisted {
            tracing::error!(error = %e, action = id, "cannot persist the action outcome");
        }
        let who = approver_label(&action);
        let from_telegram = matches!(action.decided_by, Some(DecidedBy::Telegram(_)));
        let verb = if outcome.is_ok() { "Eseguita" } else { "Fallita" };
        inner.log(NewActivity {
            api_key_id: action.api_key_id.clone(),
            api_key_name: action.api_key_name.clone(),
            kind: ActivityKind::Execute,
            tool: Some(action.tool.clone()),
            summary: truncate(&format!("{verb}: {} (approvata da {who})", action.summary), describe::SUMMARY_MAX_CHARS),
            ok: outcome.is_ok(),
            error: error_text,
            duration_ms: duration_ms(started),
            action_id: Some(id.to_owned()),
            origin: from_telegram.then_some(flusso_core::models::ActivityOrigin::Telegram),
            actor: if from_telegram { action.decided_by_name.clone() } else { None },
        });
        inner.publish_queue();
        inner.notify_final(id);
        inner.store.get_action(id)
    }

    // ------------------------------------------------------------------------------ queue

    fn not_pending(&self, id: &str) -> CoreError {
        match self.inner.store.get_action(id) {
            Ok(a) if a.status == ActionStatus::Pending => {
                // Still pending but past its expiry: expire it now instead of waiting for the sweep.
                if let Err(e) = self.run_housekeeping() {
                    tracing::warn!(error = %e, "cannot expire overdue actions");
                }
                CoreError::Conflict("the action has expired and can no longer be approved".into())
            }
            Ok(a) => CoreError::Conflict(format!("the action is no longer pending (status: {})", a.status)),
            Err(e) => e,
        }
    }

    /// Approves a pending action and runs it; returns the final state.
    pub async fn approve(&self, id: &str, note: Option<String>) -> Result<Action> {
        self.approve_as(id, &Decider::user(), note).await
    }

    /// [`Engine::approve`] for any decider (the user at the app, an approver from Telegram):
    /// the same atomic `pending -> approved` transition, the same hold check under the same
    /// lock, the same execution. There is no other way to approve an action.
    pub async fn approve_as(&self, id: &str, by: &Decider, note: Option<String>) -> Result<Action> {
        let note = note.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty());
        let approved = {
            let held = read_lock(&self.inner.approval_hold);
            if *held {
                return Err(CoreError::Conflict(APPROVALS_HELD.into()));
            }
            self.inner.store.approve_action(id, by, note.as_deref())?
        };
        if !approved {
            return Err(self.not_pending(id));
        }
        self.inner.publish_queue();
        self.execute_spawned(id).await
    }

    /// Rejects a pending action; the note is returned to the AI.
    pub async fn reject(&self, id: &str, note: Option<String>) -> Result<Action> {
        self.reject_as(id, &Decider::user(), note).await
    }

    /// [`Engine::reject`] for any decider.
    pub async fn reject_as(&self, id: &str, who: &Decider, note: Option<String>) -> Result<Action> {
        let note = note.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty());
        if !self.inner.store.reject_action(id, who, note.as_deref())? {
            return Err(self.not_pending(id));
        }
        let a = self.inner.store.get_action(id)?;
        let by = match via_label(who) {
            Some(label) => format!("Rifiutata da {label}"),
            None => "Rifiutata dall'utente".to_owned(),
        };
        self.inner.log_system_as(format!("{by}: {}", a.summary), Some(id.to_owned()), Some(who));
        self.inner.publish_queue();
        self.inner.notify_final(id);
        Ok(a)
    }

    /// Cancels a pending action on behalf of the user (not shown to the AI as a rejection).
    pub async fn cancel(&self, id: &str, note: Option<String>) -> Result<Action> {
        if !self.inner.store.cancel_action(id, None, note.as_deref())? {
            return Err(self.not_pending(id));
        }
        let a = self.inner.store.get_action(id)?;
        self.inner.log_system(format!("Annullata: {}", a.summary), Some(id.to_owned()));
        self.inner.publish_queue();
        self.inner.notify_final(id);
        Ok(a)
    }

    async fn reprepare(&self, id: &str, args: &Value) -> Result<(Action, Prepared)> {
        let action = self.inner.store.get_action(id)?;
        if action.status != ActionStatus::Pending {
            return Err(self.not_pending(id));
        }
        if !args.is_object() {
            return Err(CoreError::InvalidInput("arguments must be a JSON object".into()));
        }
        let key =
            match &action.api_key_id {
                Some(k) => self.inner.store.get_api_key(k).map_err(|_| {
                    CoreError::Conflict("the API key that requested this action no longer exists".into())
                })?,
                None => access::unrestricted_key(),
            };
        let prepared = self.inner.prepare(&key, &action.tool, args).await.map_err(ToolError::into_core)?;
        Ok((action, prepared))
    }

    /// Validates edited arguments and returns the regenerated summary/preview (nothing saved).
    pub async fn preview_args(&self, id: &str, args: Value) -> Result<ActionDraftPreview> {
        let (_, p) = self.reprepare(id, &args).await?;
        Ok(ActionDraftPreview { summary: p.summary, preview: p.preview })
    }

    /// Replaces the arguments (keeping the originals), then approves and runs the action.
    pub async fn edit_and_approve(&self, id: &str, args: Value, note: Option<String>) -> Result<Action> {
        let (_, p) = self.reprepare(id, &args).await?;
        let Prepared { summary, preview, resource } = p;
        let ResourceRef { kind, id: rid, label } = match resource {
            Some(r) => r,
            None => {
                ResourceRef { kind: flusso_core::models::ResourceKind::Folder, id: String::new(), label: String::new() }
            }
        };
        let has_resource = !rid.is_empty();
        let update = ActionArgsUpdate {
            args,
            summary,
            preview,
            resource_kind: has_resource.then_some(kind),
            resource_id: has_resource.then_some(rid),
            resource_label: has_resource.then_some(label),
        };
        if !self.inner.store.update_pending_action_args(id, &update)? {
            return Err(self.not_pending(id));
        }
        self.approve(id, note).await
    }

    /// Approves several actions (executed concurrently).
    pub async fn approve_bulk(&self, ids: &[String]) -> BulkResult {
        let mut set = tokio::task::JoinSet::new();
        for id in ids {
            let engine = self.clone();
            let id = id.clone();
            set.spawn(async move {
                let r = engine.approve(&id, None).await;
                (id, r)
            });
        }
        let mut out = BulkResult::default();
        while let Some(joined) = set.join_next().await {
            match joined {
                Ok((id, Ok(_))) => out.succeeded.push(id),
                Ok((id, Err(e))) => out.failed.push(BulkFailure { id, error: e.to_string() }),
                Err(e) => tracing::error!(error = %e, "bulk approve task failed"),
            }
        }
        let order = |v: &str| ids.iter().position(|x| x == v).unwrap_or(usize::MAX);
        out.succeeded.sort_by_key(|id| order(id));
        out.failed.sort_by_key(|f| order(&f.id));
        out
    }

    pub async fn reject_bulk(&self, ids: &[String], note: Option<String>) -> BulkResult {
        let mut out = BulkResult::default();
        for id in ids {
            match self.reject(id, note.clone()).await {
                Ok(_) => out.succeeded.push(id.clone()),
                Err(e) => out.failed.push(BulkFailure { id: id.clone(), error: e.to_string() }),
            }
        }
        out
    }

    /// "Approva sempre azioni come questa": creates the rule, then approves and runs the
    /// (pending) action. If the action can no longer be approved (expired, decided meanwhile)
    /// the rule is removed again and the error returned: the user never ends up with a new
    /// standing permission while believing the action itself ran. A failed *execution* keeps
    /// the rule (the action was approved; its outcome is in the returned action).
    pub async fn create_rule_from_action(&self, id: &str, how: &RuleFromAction) -> Result<RuleFromActionResult> {
        if self.inner.store.get_action(id)?.status != ActionStatus::Pending {
            return Err(self.not_pending(id));
        }
        let rule = self.inner.store.create_rule_from_action(id, how)?;
        let action = match self.approve(id, Some("Approvata creando una regola automatica".into())).await {
            Ok(action) => action,
            Err(e) => {
                if let Err(del) = self.inner.store.delete_auto_rule(&rule.id) {
                    tracing::error!(error = %del, "cannot remove the rule of an action that was not approved");
                }
                return Err(e);
            }
        };
        self.inner.log_system(format!("Nuova regola automatica per {}", rule.tool), Some(id.to_owned()));
        Ok(RuleFromActionResult { rule, action })
    }

    // ------------------------------------------------------------------------------ connection tests

    /// Tests a mail account; `password = None` uses the stored one. Saved accounts get
    /// their `last_check_*` fields updated.
    pub async fn test_mail_account(&self, account: &MailAccount, password: Option<&str>) -> ConnectionTestResult {
        let secret = match password {
            Some(p) => Zeroizing::new(p.to_owned()),
            None => match self.inner.mail_secret(account) {
                Ok(s) => s,
                Err(e) => return failed_test(e.code(), &e.to_string()),
            },
        };
        let started = Instant::now();
        let r = self.inner.mail.test_connection(account, &secret).await;
        let result = connection_result(r, started);
        if account.id != UNSAVED_ID
            && let Err(e) = self.inner.store.record_mail_account_check(
                &account.id,
                result.ok,
                (!result.ok).then_some(result.message.as_str()),
            )
        {
            tracing::debug!(error = %e, "cannot record the mail check");
        }
        result
    }

    /// Tests a folder; `secret = None` uses the stored credential.
    pub async fn test_folder(&self, folder: &Folder, secret: Option<&str>) -> ConnectionTestResult {
        let mut handle = match self.inner.folder_handle(folder) {
            Ok(h) => h,
            Err(e) => return failed_test(e.code(), &e.to_string()),
        };
        if let Some(s) = secret {
            handle.secret = Some(Zeroizing::new(s.to_owned()));
        }
        let started = Instant::now();
        let r = self.inner.storage.test_connection(&handle.ctx()).await;
        connection_result(r, started)
    }
}

/// «Mario via Telegram» for a decision that did not come from the app.
fn via_label(who: &Decider) -> Option<String> {
    match (&who.by, who.name.as_deref()) {
        (DecidedBy::Telegram(_), Some(name)) => Some(format!("{} via Telegram", truncate(name, 64))),
        (DecidedBy::Telegram(_), None) => Some("Telegram".to_owned()),
        _ => None,
    }
}

fn failed_test(code: &str, message: &str) -> ConnectionTestResult {
    ConnectionTestResult {
        ok: false,
        message: message.to_owned(),
        latency_ms: None,
        details: vec![],
        error_code: Some(code.to_owned()),
    }
}

fn connection_result(
    r: flusso_core::BackendResult<flusso_core::backend::ConnectionReport>,
    started: Instant,
) -> ConnectionTestResult {
    match r {
        Ok(rep) => ConnectionTestResult {
            ok: true,
            message: if rep.message.trim().is_empty() { "Connessione riuscita".into() } else { rep.message },
            latency_ms: Some(rep.latency_ms),
            details: rep.details,
            error_code: None,
        },
        Err(e) => {
            let mut res = failed_test(e.code(), &e.to_string());
            res.latency_ms = duration_ms(started);
            res
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule() -> AutoRule {
        AutoRule {
            id: "r1".into(),
            tool: "files_write".into(),
            api_key_id: None,
            resource_kind: None,
            resource_id: None,
            note: None,
            enabled: true,
            created_at: now(),
            hits: 0,
        }
    }

    fn d(k: KeyApproval, auto_all: bool, tool: ToolApproval, r: Option<AutoRule>) -> Option<DecidedBy> {
        decide(k, auto_all, tool, || Ok(r)).unwrap()
    }

    #[test]
    fn decision_precedence() {
        use KeyApproval::*;
        use ToolApproval::*;
        // key auto-approve wins over everything (block is refused earlier, in step 1)
        assert_eq!(d(AutoApprove, false, Ask, None), Some(DecidedBy::Key));
        // always-ask beats global auto, tool auto and rules
        assert_eq!(d(AlwaysAsk, true, Auto, Some(rule())), None);
        // inherit: global auto, then tool auto, then rule
        assert_eq!(d(Inherit, true, Ask, Some(rule())), Some(DecidedBy::Auto));
        assert_eq!(d(Inherit, false, Auto, Some(rule())), Some(DecidedBy::Auto));
        assert_eq!(d(Inherit, false, Ask, Some(rule())), Some(DecidedBy::Rule("r1".into())));
        assert_eq!(d(Inherit, false, Ask, None), None);
        // the rule lookup is not even consulted when not needed
        let called = std::cell::Cell::new(false);
        let r = decide(AlwaysAsk, false, Ask, || {
            called.set(true);
            Ok(None)
        });
        assert_eq!(r.unwrap(), None);
        assert!(!called.get());
    }
}
