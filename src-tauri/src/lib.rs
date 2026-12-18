//! # flusso-desktop
//!
//! The FlussoMCP desktop shell (Tauri 2). It wires `flusso-core` (store, vault, config),
//! the mail and storage backends and the `flusso-engine` (approval queue + MCP HTTP server)
//! together, exposes every command of `src/lib/api/commands.ts` to the webview, forwards the
//! core events, and owns the tray, notifications and single-instance behaviour.
//!
//! Startup (see `docs/CONTRACTS.md` section 4): data dir -> pending restore -> store ->
//! vault (recovery dialog on a master-key problem) -> engine (stale actions failed, overdue
//! expired, housekeeping) -> MCP server per settings (a bind error such as "port in use" is
//! kept in the status and shown by the UI; the app still opens) -> daily auto-backup ->
//! automatic update check (release builds; announces, never installs: see [`updater`]).

pub mod commands;
pub mod error;
mod events;
mod logging;
pub mod state;
pub mod telegram;
mod tray;
pub mod updater;

use std::sync::Arc;
use std::time::Duration;

use flusso_core::{CoreError, DataPaths, EventBus, SecretVault, Store, config};
use flusso_engine::Engine;
use flusso_files::FilesBackend;
use flusso_mail::ImapSmtpBackend;
use tauri::{AppHandle, Manager, RunEvent, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind, MessageDialogResult};

pub use commands::COMMAND_NAMES;
use error::CmdError;
use state::{AppState, Core};

/// Longest wait for the MCP server to stop when quitting.
const STOP_TIMEOUT: Duration = Duration::from_secs(5);

enum StartupFailure {
    /// The vault master key is missing or does not match the stored secrets.
    MasterKey {
        store: Store,
        paths: DataPaths,
        detail: String,
    },
    Fatal(CmdError),
}

impl From<CoreError> for StartupFailure {
    fn from(e: CoreError) -> Self {
        Self::Fatal(e.into())
    }
}

/// Opens everything and starts the MCP server. Server bind errors are not fatal.
async fn startup() -> Result<Core, StartupFailure> {
    let paths = DataPaths::resolve()?;
    paths.ensure()?;
    logging::init(&paths.logs_dir());
    tracing::info!(version = env!("CARGO_PKG_VERSION"), data_dir = %paths.root.display(), "FlussoMCP starting");

    match config::apply_pending_restore(&paths) {
        Ok(Some(name)) => tracing::info!(backup = %name, "backup restored"),
        Ok(None) => {}
        Err(e) => tracing::error!(error = %e, "scheduled restore failed; keeping the current database"),
    }

    let store = Store::open(paths.db_path())?;
    let vault = match SecretVault::open(store.clone(), &paths) {
        Ok(v) => v,
        Err(CoreError::MasterKey(detail)) => return Err(StartupFailure::MasterKey { store, paths, detail }),
        Err(e) => return Err(e.into()),
    };

    let bus = EventBus::default();
    let engine =
        Engine::new(store.clone(), vault.clone(), Arc::new(ImapSmtpBackend::new()), Arc::new(FilesBackend::new()), bus);
    // First start also fails actions interrupted by a crash, expires overdue ones and starts
    // the housekeeping loop. A bind failure is reflected in `engine.status()`.
    if let Err(e) = engine.start().await {
        tracing::error!(error = %e, "MCP server not started");
    }
    let core = Core::new(paths, store, vault, engine);
    // Polls the bot if a token is saved and the bot is switched on; otherwise does nothing.
    core.telegram.start();
    Ok(core)
}

/// Windows raises no window event when only the taskbar theme changes (custom colour mode):
/// re-check it now and then so the tray glyph stays readable.
fn spawn_tray_theme_watch(app: AppHandle) {
    if !cfg!(windows) {
        return;
    }
    tauri::async_runtime::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(15));
        loop {
            tick.tick().await;
            if let Some(t) = app.try_state::<tray::Tray>() {
                t.refresh_theme_if_changed();
            }
        }
    });
}

/// Daily automatic backup with rotation (off the UI thread).
fn spawn_auto_backup(core: Arc<Core>) {
    tauri::async_runtime::spawn(async move {
        let Ok(settings) = core.store.get_settings() else { return };
        if !settings.backup.auto {
            return;
        }
        let store = core.store.clone();
        let dir = core.paths.backups_dir();
        let keep = settings.backup.keep;
        match tokio::task::spawn_blocking(move || config::backup_if_due(&store, &dir, keep)).await {
            Ok(Ok(Some(b))) => tracing::info!(file = %b.file_name, "automatic backup created"),
            Ok(Ok(None)) => {}
            Ok(Err(e)) => tracing::warn!(error = %e, "automatic backup failed"),
            Err(e) => tracing::warn!(error = %e, "automatic backup task failed"),
        }
    });
}

fn setup(app: &mut tauri::App) {
    let handle = app.handle().clone();
    app.manage(updater::UpdateService::new(handle.clone()));
    match tauri::async_runtime::block_on(startup()) {
        Ok(core) => {
            let core = Arc::new(core);
            app.manage(AppState::ready_arc(core.clone()));
            let settings = core.store.get_settings().unwrap_or_default();
            let pending = core.store.action_counts().map(|c| c.pending).unwrap_or(0);
            match tray::Tray::build(&handle, pending, settings.server.paused, settings.ui.language) {
                Ok(t) => {
                    app.manage(t);
                }
                Err(e) => tracing::error!(error = %e, "cannot create the tray icon"),
            }
            events::spawn_forwarder(handle.clone(), core.clone());
            spawn_tray_theme_watch(handle.clone());
            core.engine.publish_queue_changed();
            spawn_auto_backup(core);
            updater::UpdateService::spawn_auto_check(handle.clone());
        }
        Err(StartupFailure::MasterKey { store, paths, detail }) => {
            tracing::error!(error = %detail, "vault master key problem");
            app.manage(AppState::failed(CoreError::MasterKey(detail.clone()).into()));
            hide_main(&handle);
            master_key_dialog(&handle, store, paths, detail);
        }
        Err(StartupFailure::Fatal(e)) => {
            tracing::error!(error = %e, "startup failed");
            app.manage(AppState::failed(e.clone()));
            hide_main(&handle);
            fatal_dialog(&handle, &e);
        }
    }
}

const MK_RETRY: &str = "Riprova";
const MK_RESET: &str = "Reimposta i segreti…";
const MK_QUIT: &str = "Esci";
const MK_KEEP: &str = "Non eliminare";
const MK_CONFIRM_RESET: &str = "Elimina le password salvate";

/// The vault master key cannot be read. The safe choices come first (the default button
/// retries, closing the dialog quits): the key may only be temporarily unreadable (a locked
/// keyring, a D-Bus session not ready yet), and a reset deletes every stored password. The
/// reset needs a second, explicit confirmation.
fn master_key_dialog(handle: &AppHandle, store: Store, paths: DataPaths, detail: String) {
    let app2 = handle.clone();
    handle
        .dialog()
        .message(format!(
            "La chiave principale che protegge le password salvate non è disponibile o non \
             corrisponde.\n\nSe il portachiavi di sistema è bloccato o non è ancora pronto, \
             sbloccalo e scegli «{MK_RETRY}». Se hai copiato i dati da un altro computer, \
             ripristina il file master.key o il portachiavi.\n\nSolo se la chiave è persa davvero \
             scegli «{MK_RESET}»: la configurazione resta, ma tutte le password di account email e \
             cartelle remote verranno eliminate e andranno inserite di nuovo.\n\nDettaglio tecnico: \
             {detail}"
        ))
        .title("FlussoMCP: segreti non accessibili")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::YesNoCancelCustom(MK_RETRY.into(), MK_RESET.into(), MK_QUIT.into()))
        .show_with_result(move |r| match r {
            MessageDialogResult::Custom(l) if l == MK_RETRY => app2.restart(),
            MessageDialogResult::Yes => app2.restart(),
            MessageDialogResult::Custom(l) if l == MK_RESET => confirm_master_key_reset(&app2, store, paths),
            MessageDialogResult::No => confirm_master_key_reset(&app2, store, paths),
            _ => app2.exit(1),
        });
}

fn confirm_master_key_reset(app: &AppHandle, store: Store, paths: DataPaths) {
    let app2 = app.clone();
    app.dialog()
        .message(
            "Eliminare davvero tutte le password salvate (account email, WebDAV, Google Drive)? \
             L'operazione non si può annullare.",
        )
        .title("FlussoMCP: conferma")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::YesNoCancelCustom(MK_KEEP.into(), MK_CONFIRM_RESET.into(), MK_QUIT.into()))
        .show_with_result(move |r| {
            match &r {
                MessageDialogResult::Custom(l) if l == MK_CONFIRM_RESET => {}
                MessageDialogResult::No => {}
                // "Non eliminare" restarts (the key may be readable now), anything else quits.
                MessageDialogResult::Custom(l) if l == MK_KEEP => app2.restart(),
                MessageDialogResult::Yes => app2.restart(),
                _ => {
                    app2.exit(1);
                    return;
                }
            }
            match SecretVault::reset_master_key(store, &paths) {
                Ok(_) => {
                    tracing::warn!("vault master key reset by the user");
                    app2.restart();
                }
                Err(e) => {
                    tracing::error!(error = %e, "vault reset failed");
                    fatal_dialog(&app2, &CmdError::from(e));
                }
            }
        });
}

fn hide_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
}

fn fatal_dialog(app: &AppHandle, e: &CmdError) {
    let app2 = app.clone();
    app.dialog()
        .message(format!("FlussoMCP non può partire.\n\n{}", e.message()))
        .title("FlussoMCP")
        .kind(MessageDialogKind::Error)
        .buttons(MessageDialogButtons::OkCustom("Esci".into()))
        .show(move |_| app2.exit(1));
}

/// Tray "Pausa / Riprendi".
pub(crate) fn toggle_pause(app: &AppHandle) {
    let Some(core) = app.try_state::<AppState>().and_then(|s| s.try_core()) else { return };
    let paused = core.store.get_settings().map(|s| s.server.paused).unwrap_or(false);
    if let Err(e) = core.engine.set_paused(!paused) {
        tracing::warn!(error = %e, "cannot toggle pause from the tray");
    }
}

/// Whether an update is being downloaded or installed (quitting now would interrupt it).
fn update_in_progress(app: &AppHandle) -> bool {
    app.try_state::<updater::UpdateService>().is_some_and(|u| u.is_installing())
}

/// Stops the MCP server (bounded) and exits. While an update installs, shows the window
/// (with its progress) instead: the installer closes and reopens the app by itself.
pub(crate) fn quit(app: &AppHandle) {
    if update_in_progress(app) {
        tracing::info!("quit ignored: an update is being installed");
        tray::open_update_dialog(app);
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        stop_engine(&app).await;
        app.exit(0);
    });
}

/// Stops the Telegram polling first (no button press may arrive while the engine goes down),
/// then the MCP server.
async fn stop_engine(app: &AppHandle) {
    let Some(core) = app.try_state::<AppState>().and_then(|s| s.try_core()) else { return };
    // Held: a setting saved while the app goes down must not start the polling again.
    if tokio::time::timeout(STOP_TIMEOUT, core.telegram.stop_and_hold()).await.is_err() {
        tracing::warn!("Telegram polling did not stop in time");
    }
    if tokio::time::timeout(STOP_TIMEOUT, core.engine.stop()).await.is_err() {
        tracing::warn!("MCP server did not stop in time");
    }
}

fn close_to_tray(app: &AppHandle) -> bool {
    app.try_state::<AppState>()
        .and_then(|s| s.try_core())
        .and_then(|c| c.store.get_settings().ok())
        .is_some_and(|s| s.app.close_to_tray)
        && app.try_state::<tray::Tray>().is_some()
}

/// Entry point of the desktop app.
pub fn run() {
    let builder = tauri::Builder::default()
        // Must be the first plugin: a second launch focuses the running window and exits.
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| tray::show_main_window(app)))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_opener::init())
        // Updates are checked, downloaded and verified from Rust only (no webview permission).
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(commands::handler())
        .setup(|app| {
            setup(app);
            Ok(())
        })
        .on_window_event(|window, event| match event {
            WindowEvent::CloseRequested { api, .. } if window.label() == "main" => {
                if update_in_progress(window.app_handle()) && !close_to_tray(window.app_handle()) {
                    // Closing would quit in the middle of the installation.
                    api.prevent_close();
                    tray::open_update_dialog(window.app_handle());
                } else if close_to_tray(window.app_handle()) {
                    api.prevent_close();
                    let _ = window.hide();
                    #[cfg(target_os = "linux")]
                    if let Some(core) = window.app_handle().try_state::<AppState>().and_then(|s| s.try_core()) {
                        events::notify_hidden_to_tray(window.app_handle(), &core);
                    }
                }
            }
            WindowEvent::ThemeChanged(_) => {
                if let Some(t) = window.app_handle().try_state::<tray::Tray>() {
                    t.refresh_theme();
                }
            }
            _ => {}
        });

    let app = match builder.build(tauri::generate_context!()) {
        Ok(app) => app,
        Err(e) => {
            eprintln!("FlussoMCP: cannot start the application: {e}");
            std::process::exit(1);
        }
    };
    app.run(|app, event| match event {
        // Quit from the OS (macOS Cmd+Q / Dock / app menu, logout) while an update replaces the
        // app: keep running and show the progress. `code` is `None` only for such user exits;
        // `AppHandle::exit` / `restart` (the updater's own relaunch) pass a code and go through.
        RunEvent::ExitRequested { api, code: None, .. } if update_in_progress(app) => {
            tracing::info!("exit request ignored: an update is being installed");
            api.prevent_exit();
            tray::open_update_dialog(app);
        }
        RunEvent::Exit => {
            tauri::async_runtime::block_on(stop_engine(app));
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => tray::show_main_window(app),
        _ => {}
    });
}
