//! In-app updates from the GitHub releases, always approved by the user.
//!
//! The check and the download run here (not in the webview, whose CSP stays strict) through
//! `tauri-plugin-updater`, which verifies the minisign signature of the package against the
//! public key in `tauri.conf.json` before installing it.
//!
//! Rules:
//! - the automatic check (a few seconds after startup, then every [`AUTO_CHECK_EVERY`], only in
//!   release builds and when `updates.auto_check` is on) never installs anything, never shows an
//!   error (failures are logged) and does not announce a version the user skipped;
//! - `update_install` downloads with progress, refuses while an action is executing, stops the
//!   MCP server gracefully, installs and relaunches; pending actions stay in the database;
//! - where an in-place update is impossible (Linux deb/rpm installs, dev builds) the state is
//!   `unsupported` with the release page, so the UI offers to open it.
//!
//! Every change of state is emitted to the webview as `update-status`.

use std::collections::HashSet;
use std::convert::Infallible;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use flusso_core::models::{ActionCounts, Language, ServerState};
use flusso_core::{Timestamp, now};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::error::{CmdError, CmdResult};
use crate::state::{AppState, Core};

/// Event with the [`UpdateStatus`] on every change.
pub const UPDATE_STATUS_EVENT: &str = "update-status";
/// Event (no payload) asking the UI to show the update dialog (tray entry, notification).
pub const UPDATE_OPEN_EVENT: &str = "update-open";

/// First automatic check after startup (lets the window and the MCP server settle first).
const FIRST_AUTO_CHECK: Duration = Duration::from_secs(8);
/// Interval of the automatic check.
pub const AUTO_CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// Total timeout of the manifest request (never applied to the package download).
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
/// Longest wait to open a connection to GitHub (check and download).
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// The download gives up when no data arrives for this long (it has no total limit).
const STALL_TIMEOUT: Duration = Duration::from_secs(60);
/// Longest wait, after the MCP server stopped, for already running actions to finish.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(30);
/// Delay of the automatic check after the switch is turned on.
const WAKE_DELAY: Duration = Duration::from_secs(2);
/// Minimum interval between two progress events.
const PROGRESS_EVERY: Duration = Duration::from_millis(120);
/// Longest wait for the MCP server to stop before the installer runs.
const STOP_TIMEOUT: Duration = Duration::from_secs(5);

/// Release pages (the UI opens them when an in-place update is not possible).
pub const RELEASES_URL: &str = "https://github.com/inalto/FlussoMCP/releases";

/// State of the updater (`UpdateStatus` in `src/lib/api/types.ts`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum UpdateStatus {
    /// Nothing checked yet in this run (or the announced release was skipped).
    Idle,
    Checking,
    /// A newer release can be installed.
    Available {
        version: String,
        current_version: String,
        notes: Option<String>,
        pub_date: Option<Timestamp>,
    },
    /// Downloading the package (`total` unknown when the server sends no length).
    Downloading {
        version: String,
        downloaded: u64,
        total: Option<u64>,
    },
    /// Downloaded and signature verified; the installer is about to run.
    Ready {
        version: String,
    },
    /// The installer runs; the app closes and reopens.
    Installing {
        version: String,
    },
    UpToDate {
        checked_at: Timestamp,
        current_version: String,
    },
    /// `version` is set when the failure happened while installing an announced release
    /// (retry = install again), absent when the check itself failed (retry = check again).
    Error {
        message: String,
        version: Option<String>,
    },
    /// A newer release exists but cannot be installed in place from this build.
    Unsupported {
        reason: String,
        release_url: String,
        version: String,
        current_version: String,
        notes: Option<String>,
        pub_date: Option<Timestamp>,
    },
}

impl UpdateStatus {
    /// Version of the release this state is about, if any.
    pub fn version(&self) -> Option<&str> {
        match self {
            Self::Available { version, .. }
            | Self::Downloading { version, .. }
            | Self::Ready { version }
            | Self::Installing { version }
            | Self::Unsupported { version, .. } => Some(version),
            Self::Error { version, .. } => version.as_deref(),
            Self::Idle | Self::Checking | Self::UpToDate { .. } => None,
        }
    }

    /// The installation is under way: the app must not be closed by accident.
    pub fn is_installing(&self) -> bool {
        matches!(self, Self::Downloading { .. } | Self::Ready { .. } | Self::Installing { .. })
    }

    /// Check or installation in progress (a new check or install is refused).
    fn is_busy(&self) -> bool {
        matches!(self, Self::Checking) || self.is_installing()
    }

    /// States an automatic check may replace. It never hides an announced release; after a
    /// failed installation it may (a newer release, or the same one again, replaces the error).
    fn allows_auto_check(&self) -> bool {
        matches!(self, Self::Idle | Self::UpToDate { .. } | Self::Error { .. })
    }
}

/// Who started a check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// Timer: silent on failure, respects the skipped version.
    Auto,
    /// "Controlla ora" / command palette: ignores the skipped version, reports errors.
    Manual,
}

/// Whether a release found by a check is announced to the user.
pub fn should_announce(trigger: Trigger, version: &str, skipped: Option<&str>) -> bool {
    trigger == Trigger::Manual || skipped.is_none_or(|s| !same_version(s, version))
}

/// Semver equality tolerant of a leading `v`; plain string comparison otherwise.
pub fn same_version(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim().trim_start_matches('v'), b.trim().trim_start_matches('v'));
    match (semver::Version::parse(a), semver::Version::parse(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Whether `candidate` is newer than `current` (both semver, optional leading `v`).
pub fn is_newer(current: &str, candidate: &str) -> bool {
    let parse = |s: &str| semver::Version::parse(s.trim().trim_start_matches('v'));
    matches!((parse(current), parse(candidate)), (Ok(c), Ok(n)) if n > c)
}

/// Why this build cannot update itself in place (`None` = it can).
///
/// `os` is `std::env::consts::OS`; `appimage` the `APPIMAGE` variable set by the AppImage
/// runtime; `debug` = `cfg!(debug_assertions)`.
pub fn unsupported_reason(os: &str, appimage: Option<&str>, debug: bool) -> Option<&'static str> {
    if debug {
        return Some(
            "Questa è una build di sviluppo: l'aggiornamento automatico funziona solo con l'app installata da una release.",
        );
    }
    if os == "linux" && appimage.is_none_or(|p| p.trim().is_empty()) {
        return Some(
            "FlussoMCP è installato con un pacchetto deb o rpm, che non si aggiorna da solo: scarica il nuovo pacchetto \
             dalla pagina della release (oppure usa l'AppImage, che si aggiorna dall'app).",
        );
    }
    None
}

/// Release page of a version.
pub fn release_url(version: &str) -> String {
    format!("{RELEASES_URL}/tag/v{}", version.trim().trim_start_matches('v'))
}

/// Refuses the installation while actions are running (they would be interrupted by the
/// restart and marked failed). Pending actions are fine: they stay in the queue.
pub fn install_blocker(counts: &ActionCounts) -> Option<String> {
    let running = counts.executing + counts.approved;
    match running {
        0 => None,
        1 => Some(
            "Un'azione approvata è ancora in esecuzione: attendi che finisca, poi aggiorna (il riavvio la \
             interromperebbe)."
                .to_owned(),
        ),
        n => Some(format!(
            "{n} azioni approvate sono ancora in esecuzione: attendi che finiscano, poi aggiorna (il riavvio le \
             interromperebbe)."
        )),
    }
}

/// Converts the release date of the manifest.
fn pub_date(update: &Update) -> Option<Timestamp> {
    let d = update.date?;
    let nanos = d.unix_timestamp_nanos();
    let secs = i64::try_from(nanos.div_euclid(1_000_000_000)).ok()?;
    let sub = u32::try_from(nanos.rem_euclid(1_000_000_000)).ok()?;
    chrono::DateTime::from_timestamp(secs, sub - sub % 1_000_000)
}

/// Release notes as plain text (the UI renders them without HTML), trimmed and bounded.
pub fn clean_notes(body: Option<&str>) -> Option<String> {
    const MAX: usize = 20_000;
    let body = body?.replace("\r\n", "\n");
    let body = body.trim();
    if body.is_empty() {
        return None;
    }
    let mut out: String = body.chars().take(MAX).collect();
    if body.chars().count() > MAX {
        out.push('…');
    }
    Some(out)
}

/// Italian message for an updater failure.
fn error_message(e: &tauri_plugin_updater::Error) -> String {
    use tauri_plugin_updater::Error as E;
    match e {
        E::Reqwest(_) | E::Network(_) => format!("Impossibile contattare GitHub per gli aggiornamenti: {e}"),
        E::ReleaseNotFound => "Non è stato trovato nessun aggiornamento pubblicato.".to_owned(),
        E::Minisign(_)
        | E::SignatureUtf8(_)
        | E::Base64(_)
        | E::SignedVersionMismatch { .. }
        | E::MissingSignedVersion => {
            "La firma del pacchetto di aggiornamento non è valida: l'aggiornamento non è stato installato.".to_owned()
        }
        E::TargetNotFound(_) | E::TargetsNotFound(_) => {
            "La release non contiene un pacchetto per questo sistema operativo.".to_owned()
        }
        other => format!("Aggiornamento non riuscito: {other}"),
    }
}

#[derive(Default)]
struct Inner {
    status: Option<UpdateStatus>,
    /// The release announced by the last check (kept for install / retry).
    update: Option<Update>,
    /// Versions already announced with a notification in this run.
    notified: HashSet<String>,
    /// Versions the user postponed ("Più tardi") in this run.
    dismissed: HashSet<String>,
}

/// Updater state, managed by Tauri.
pub struct UpdateService {
    app: AppHandle,
    inner: Mutex<Inner>,
    /// One check or installation at a time. A manual check waits for a running automatic one
    /// (and then runs, ignoring the skipped version); the installation holds it until the app
    /// restarts or the attempt fails.
    op: Arc<tokio::sync::Mutex<()>>,
    /// Last known `updates.auto_check` (to notice the switch going from off to on).
    auto_check: AtomicBool,
    /// Wakes the automatic check loop (the switch was turned on).
    wake: tokio::sync::Notify,
}

/// Applies the network limits of the updater requests: a total timeout only for the small
/// manifest; the package download has no total limit (a slow link may need many minutes) but
/// gives up when the connection cannot be opened or stalls.
fn updater_for_check(app: &AppHandle) -> tauri_plugin_updater::Result<tauri_plugin_updater::Updater> {
    app.updater_builder()
        .timeout(CHECK_TIMEOUT)
        .configure_client(|client| client.connect_timeout(CONNECT_TIMEOUT).read_timeout(STALL_TIMEOUT))
        .build()
}

/// The download of an announced release: same client limits as the check minus its total
/// timeout, which `tauri-plugin-updater` would otherwise apply to the whole download too.
fn for_download(mut update: Update) -> Update {
    update.timeout = None;
    update
}

impl UpdateService {
    pub fn new(app: AppHandle) -> Self {
        Self {
            app,
            inner: Mutex::new(Inner::default()),
            op: Arc::new(tokio::sync::Mutex::new(())),
            auto_check: AtomicBool::new(false),
            wake: tokio::sync::Notify::new(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn status(&self) -> UpdateStatus {
        self.lock().status.clone().unwrap_or(UpdateStatus::Idle)
    }

    pub fn is_installing(&self) -> bool {
        self.status().is_installing()
    }

    fn set_status(&self, status: UpdateStatus) {
        {
            let mut inner = self.lock();
            if inner.status.as_ref() == Some(&status) {
                return;
            }
            inner.status = Some(status.clone());
        }
        if let Err(e) = self.app.emit(UPDATE_STATUS_EVENT, &status) {
            tracing::debug!(error = %e, "cannot emit update-status");
        }
        if let Some(t) = self.app.try_state::<crate::tray::Tray>() {
            let offered = match &status {
                UpdateStatus::Available { version, .. } | UpdateStatus::Unsupported { version, .. } => {
                    Some(version.clone())
                }
                s if s.is_installing() => s.version().map(str::to_owned),
                UpdateStatus::Error { version: Some(v), .. } => Some(v.clone()),
                _ => None,
            };
            t.set_update(offered);
        }
    }

    /// Checks GitHub for a newer release. Manual checks report errors in the state; automatic
    /// ones are silent (logged) and keep the previous state.
    pub async fn check(&self, trigger: Trigger) -> UpdateStatus {
        let previous = self.status();
        if previous.is_busy() || (trigger == Trigger::Auto && !previous.allows_auto_check()) {
            return previous;
        }
        let _op = match trigger {
            // The timer skips a round when something else runs.
            Trigger::Auto => match self.op.try_lock() {
                Ok(g) => g,
                Err(_) => return self.status(),
            },
            // The user asked: wait for a running automatic check, then check for real.
            Trigger::Manual => self.op.lock().await,
        };
        let previous = self.status();
        if previous.is_busy() || (trigger == Trigger::Auto && !previous.allows_auto_check()) {
            return previous;
        }
        if trigger == Trigger::Manual {
            self.set_status(UpdateStatus::Checking);
        }
        let current_version = self.app.package_info().version.to_string();
        let result = match updater_for_check(&self.app) {
            Ok(updater) => updater.check().await,
            Err(e) => Err(e),
        };
        let update = match result {
            Ok(u) => u,
            Err(e) => {
                tracing::warn!(error = %e, ?trigger, "update check failed");
                match trigger {
                    Trigger::Auto => self.set_status(previous),
                    Trigger::Manual => {
                        self.set_status(UpdateStatus::Error { message: error_message(&e), version: None })
                    }
                }
                return self.status();
            }
        };
        let Some(update) = update else {
            tracing::info!(%current_version, "no update available");
            self.lock().update = None;
            self.set_status(UpdateStatus::UpToDate { checked_at: now(), current_version });
            return self.status();
        };

        let version = update.version.clone();
        let skipped = self.skipped_version();
        if !should_announce(trigger, &version, skipped.as_deref()) {
            tracing::info!(%version, "update available but skipped by the user");
            if previous.version().is_none() {
                self.lock().update = None;
            }
            self.set_status(previous);
            return self.status();
        }
        tracing::info!(%version, %current_version, "update available");
        let notes = clean_notes(update.body.as_deref());
        let pub_date = pub_date(&update);
        let appimage = std::env::var("APPIMAGE").ok();
        let status = match unsupported_reason(std::env::consts::OS, appimage.as_deref(), cfg!(debug_assertions)) {
            None => UpdateStatus::Available { version: version.clone(), current_version, notes, pub_date },
            Some(reason) => UpdateStatus::Unsupported {
                reason: reason.to_owned(),
                release_url: release_url(&version),
                version: version.clone(),
                current_version,
                notes,
                pub_date,
            },
        };
        self.lock().update = Some(update);
        self.set_status(status);
        self.notify_available(&version);
        self.status()
    }

    fn skipped_version(&self) -> Option<String> {
        self.app
            .try_state::<AppState>()
            .and_then(|s| s.try_core())
            .and_then(|c| c.store.get_settings().ok())
            .and_then(|s| s.updates.skipped_version)
    }

    /// One native notification per version, only when the window is not in front.
    fn notify_available(&self, version: &str) {
        {
            let mut inner = self.lock();
            if inner.dismissed.contains(version) || !inner.notified.insert(version.to_owned()) {
                return;
            }
        }
        let Some(core) = self.app.try_state::<AppState>().and_then(|s| s.try_core()) else { return };
        // Telegram: once per version too, and only if the user asked for it (checked there).
        let (telegram, announced) = (core.telegram.clone(), version.to_owned());
        tauri::async_runtime::spawn(async move { telegram.notify_update(&announced).await });
        let Ok(settings) = core.store.get_settings() else { return };
        if !settings.notifications.enabled || crate::events::window_in_front(&self.app) {
            return;
        }
        let (title, body) = match settings.ui.language {
            Language::It => (
                format!("FlussoMCP {version} è disponibile"),
                "Apri FlussoMCP per vedere le novità e aggiornare quando vuoi.".to_owned(),
            ),
            Language::En => (
                format!("FlussoMCP {version} is available"),
                "Open FlussoMCP to see what's new and update when you like.".to_owned(),
            ),
        };
        if let Err(e) = self.app.notification().builder().title(title).body(body).show() {
            tracing::debug!(error = %e, "cannot show the update notification");
        }
    }

    /// "Più tardi": no more notifications nor automatic dialogs for this version in this run.
    pub fn dismiss(&self) -> UpdateStatus {
        let status = self.status();
        if let Some(v) = status.version() {
            self.lock().dismissed.insert(v.to_owned());
        }
        status
    }

    /// "Salta questa versione": remembered in the settings; the automatic check stays quiet
    /// until a newer release appears.
    pub fn skip(&self) -> CmdResult<UpdateStatus> {
        let status = self.status();
        if status.is_busy() {
            return Err(CmdError::invalid("L'aggiornamento è già in corso: non si può più saltare questa versione."));
        }
        let Some(version) = status.version().map(str::to_owned) else {
            return Err(CmdError::invalid("Non c'è nessun aggiornamento da saltare."));
        };
        let core = self.app.state::<AppState>().core()?;
        let settings = core.store.set_skipped_update_version(Some(&version))?;
        core.engine.events().publish(flusso_core::AppEvent::SettingsChanged(settings));
        self.lock().update = None;
        tracing::info!(%version, "update skipped by the user");
        self.set_status(UpdateStatus::Idle);
        Ok(self.status())
    }

    /// Validates and starts the installation in the background (progress via events).
    ///
    /// From here until the restart (or a failure) the engine holds approvals: the user cannot
    /// approve and nothing is approved automatically, so no action starts executing that the
    /// restart would cut off. Actions approved before keep running and are waited for.
    pub fn start_install(&self) -> CmdResult<UpdateStatus> {
        let status = self.status();
        let version = match &status {
            UpdateStatus::Available { version, .. } => version.clone(),
            UpdateStatus::Error { version: Some(v), .. } => v.clone(),
            UpdateStatus::Unsupported { reason, .. } => return Err(CmdError::invalid(reason.clone())),
            s if s.is_installing() => return Ok(status),
            _ => return Err(CmdError::invalid("Non c'è nessun aggiornamento da installare: controlla di nuovo.")),
        };
        let update = self.lock().update.clone().ok_or_else(|| {
            CmdError::invalid("L'aggiornamento annunciato non è più disponibile: controlla di nuovo.")
        })?;
        let core = self.app.state::<AppState>().core()?;
        let Ok(op) = self.op.clone().try_lock_owned() else {
            return Err(CmdError::invalid("Un controllo degli aggiornamenti è in corso: riprova tra poco."));
        };
        core.engine.hold_approvals(true);
        let counts = match core.store.action_counts() {
            Ok(c) => c,
            Err(e) => {
                core.engine.hold_approvals(false);
                return Err(e.into());
            }
        };
        if let Some(msg) = install_blocker(&counts) {
            core.engine.hold_approvals(false);
            return Err(CmdError::new("conflict", msg));
        }
        self.set_status(UpdateStatus::Downloading { version: version.clone(), downloaded: 0, total: None });
        let app = self.app.clone();
        tauri::async_runtime::spawn(async move {
            let _op = op;
            let svc = app.state::<UpdateService>();
            let mut restart_server = false;
            let Err(message) = svc.install(&core, update, &version, &mut restart_server).await;
            tracing::error!(%message, %version, "update installation failed");
            // Nothing was replaced: lift the hold and bring the MCP server back.
            core.engine.hold_approvals(false);
            if restart_server && let Err(e) = core.engine.start().await {
                tracing::error!(error = %e, "MCP server not restarted after a failed update");
            }
            // Held stopped in `install`; starts again only if the settings say so.
            core.telegram.release().await;
            svc.set_status(UpdateStatus::Error { message, version: Some(version) });
        });
        Ok(self.status())
    }

    /// Download, verify, stop the server, wait for running actions, install, relaunch. Returns
    /// only on failure; `restart_server` tells whether the MCP server was stopped meanwhile.
    async fn install(
        &self,
        core: &Core,
        update: Update,
        version: &str,
        restart_server: &mut bool,
    ) -> Result<Infallible, String> {
        let update = for_download(update);
        let mut downloaded: u64 = 0;
        let mut last_emit = Instant::now() - PROGRESS_EVERY;
        let bytes = update
            .download(
                |chunk, total| {
                    downloaded += chunk as u64;
                    if last_emit.elapsed() >= PROGRESS_EVERY {
                        last_emit = Instant::now();
                        self.set_status(UpdateStatus::Downloading { version: version.to_owned(), downloaded, total });
                    }
                },
                || {},
            )
            .await
            .map_err(|e| error_message(&e))?;
        // `download` verified the signature against the public key in tauri.conf.json.
        self.set_status(UpdateStatus::Ready { version: version.to_owned() });

        self.set_status(UpdateStatus::Installing { version: version.to_owned() });
        tracing::info!(%version, "stopping the MCP server before installing the update");
        *restart_server = core.engine.status().state == ServerState::Running;
        if tokio::time::timeout(STOP_TIMEOUT, core.engine.stop()).await.is_err() {
            *restart_server = true;
            return Err(
                "Il server MCP non si è fermato in tempo: l'aggiornamento è stato annullato, riprova.".to_owned()
            );
        }
        // Until here the bot answered the taps with "update in progress"; from now on it is off
        // and stays off whatever setting is saved meanwhile, until the restart or `release`.
        core.telegram.stop_and_hold().await;
        // Approvals are held, so these counts only go down: wait for the actions that were
        // already approved or executing to finish before the restart cuts them off.
        let deadline = Instant::now() + DRAIN_TIMEOUT;
        loop {
            let counts = core.store.action_counts().map_err(|e| e.to_string())?;
            match install_blocker(&counts) {
                None => break,
                Some(msg) if Instant::now() >= deadline => return Err(msg),
                Some(_) => tokio::time::sleep(Duration::from_millis(250)).await,
            }
        }
        tracing::info!(%version, "installing the update");
        // Windows: runs the NSIS installer (passive) and exits; it relaunches the app itself.
        let installed = tauri::async_runtime::spawn_blocking(move || update.install(bytes))
            .await
            .map_err(|e| format!("Installazione interrotta: {e}"))?;
        if let Err(e) = installed {
            return Err(error_message(&e));
        }
        tracing::info!(%version, "update installed, relaunching");
        self.app.restart();
    }

    /// The `updates.auto_check` setting changed: switching it on runs a check soon instead of
    /// at the next tick of the timer.
    pub fn auto_check_changed(&self, enabled: bool) {
        if !self.auto_check.swap(enabled, Ordering::SeqCst) && enabled {
            self.wake.notify_one();
        }
    }

    fn auto_check_enabled(&self) -> bool {
        self.app
            .try_state::<AppState>()
            .and_then(|s| s.try_core())
            .and_then(|c| c.store.get_settings().ok())
            .is_some_and(|s| s.updates.auto_check)
    }

    /// Automatic check loop (release builds only).
    pub fn spawn_auto_check(app: AppHandle) {
        if cfg!(debug_assertions) {
            tracing::debug!("automatic update check disabled in dev builds");
            return;
        }
        {
            let svc = app.state::<UpdateService>();
            svc.auto_check.store(svc.auto_check_enabled(), Ordering::SeqCst);
        }
        tauri::async_runtime::spawn(async move {
            let mut wait = FIRST_AUTO_CHECK;
            loop {
                let svc = app.state::<UpdateService>();
                tokio::select! {
                    () = tokio::time::sleep(wait) => {}
                    () = svc.wake.notified() => tokio::time::sleep(WAKE_DELAY).await,
                }
                if svc.auto_check_enabled() {
                    svc.check(Trigger::Auto).await;
                }
                wait = AUTO_CHECK_EVERY;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_comparison() {
        assert!(is_newer("0.1.0", "0.2.0"));
        assert!(is_newer("0.1.0", "v0.1.1"));
        assert!(is_newer("0.2.0-beta.1", "0.2.0"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("0.2.0", "0.1.9"));
        assert!(!is_newer("0.2.0", "nonsense"));
        assert!(same_version("v1.2.3", "1.2.3"));
        assert!(!same_version("1.2.3", "1.2.4"));
        assert!(same_version("weird", "weird"));
    }

    #[test]
    fn skip_logic() {
        assert!(should_announce(Trigger::Auto, "0.2.0", None));
        assert!(!should_announce(Trigger::Auto, "0.2.0", Some("0.2.0")));
        assert!(!should_announce(Trigger::Auto, "0.2.0", Some("v0.2.0")));
        assert!(should_announce(Trigger::Auto, "0.3.0", Some("0.2.0")), "a newer release is announced again");
        assert!(should_announce(Trigger::Manual, "0.2.0", Some("0.2.0")), "manual checks ignore the skip");
    }

    #[test]
    fn unsupported_detection() {
        assert!(unsupported_reason("linux", None, false).unwrap().contains("deb"));
        assert!(unsupported_reason("linux", Some(""), false).is_some());
        assert_eq!(unsupported_reason("linux", Some("/home/u/FlussoMCP.AppImage"), false), None);
        assert_eq!(unsupported_reason("windows", None, false), None);
        assert_eq!(unsupported_reason("macos", None, false), None);
        assert!(unsupported_reason("windows", None, true).unwrap().contains("sviluppo"));
        assert_eq!(release_url("v0.2.0"), "https://github.com/inalto/FlussoMCP/releases/tag/v0.2.0");
    }

    #[test]
    fn install_blocked_by_running_actions() {
        let mut c = ActionCounts { pending: 4, ..Default::default() };
        assert_eq!(install_blocker(&c), None, "pending actions survive the restart");
        c.executing = 1;
        assert!(install_blocker(&c).unwrap().starts_with("Un'azione"));
        c.approved = 2;
        assert!(install_blocker(&c).unwrap().starts_with("3 azioni"));
    }

    #[test]
    fn state_machine_guards() {
        let avail = UpdateStatus::Available {
            version: "0.2.0".into(),
            current_version: "0.1.0".into(),
            notes: None,
            pub_date: None,
        };
        assert!(!avail.allows_auto_check(), "an announced release is not hidden by the timer");
        assert!(!avail.is_busy());
        assert!(UpdateStatus::Idle.allows_auto_check());
        assert!(UpdateStatus::Error { message: "x".into(), version: None }.allows_auto_check());
        assert!(
            UpdateStatus::Error { message: "x".into(), version: Some("0.2.0".into()) }.allows_auto_check(),
            "a failed install does not stop the timer: a fixed release must still be found"
        );
        let dl = UpdateStatus::Downloading { version: "0.2.0".into(), downloaded: 1, total: Some(2) };
        assert!(dl.is_installing() && dl.is_busy());
        assert!(UpdateStatus::Checking.is_busy() && !UpdateStatus::Checking.is_installing());
        assert_eq!(dl.version(), Some("0.2.0"));
        assert_eq!(UpdateStatus::Idle.version(), None);
    }

    #[test]
    fn serializes_with_state_tag() {
        let v =
            serde_json::to_value(UpdateStatus::Downloading { version: "0.2.0".into(), downloaded: 10, total: None })
                .unwrap();
        assert_eq!(v, serde_json::json!({"state": "downloading", "version": "0.2.0", "downloaded": 10, "total": null}));
        assert_eq!(serde_json::to_value(UpdateStatus::Idle).unwrap(), serde_json::json!({"state": "idle"}));
    }

    #[test]
    fn notes_are_trimmed_and_bounded() {
        assert_eq!(clean_notes(None), None);
        assert_eq!(clean_notes(Some("  \r\n ")), None);
        assert_eq!(clean_notes(Some("- a\r\n- b\n")).as_deref(), Some("- a\n- b"));
        let long = "x".repeat(30_000);
        assert_eq!(clean_notes(Some(&long)).unwrap().chars().count(), 20_001);
    }
}
