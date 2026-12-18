//! Forwards [`AppEvent`]s from the core bus to the webview, keeps the tray in sync and shows
//! a native notification when a new action waits for approval while the window is not in
//! front.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use flusso_core::AppEvent;
use flusso_core::models::{ActionFilter, ActionStatus, Language, TelegramSettings};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;
use tokio::sync::broadcast::error::RecvError;

use crate::state::Core;
use crate::tray::Tray;

/// New pending actions arriving within this window share one notification (a batch of tool
/// calls must not produce one toast per action).
const NOTIFY_COALESCE: Duration = Duration::from_millis(1500);

/// Spawns the forwarding task (runs for the whole life of the app).
pub fn spawn_forwarder(app: AppHandle, core: Arc<Core>) {
    let mut rx = core.engine.events().subscribe();
    let notify_scheduled = Arc::new(AtomicBool::new(false));
    tauri::async_runtime::spawn(async move {
        let mut last_pending = core.store.action_counts().map(|c| c.pending).unwrap_or(0);
        let mut last_telegram = core.store.get_settings().ok().map(|s| s.telegram);
        loop {
            let event = match rx.recv().await {
                Ok(ev) => ev,
                Err(RecvError::Lagged(n)) => {
                    tracing::debug!(skipped = n, "event forwarder lagged; refreshing counts");
                    match core.store.action_counts() {
                        Ok(c) => AppEvent::QueueChanged(c),
                        Err(_) => continue,
                    }
                }
                Err(RecvError::Closed) => break,
            };
            // Data fields shown as they are by the UI get the same Italian texts as command errors.
            let event = match event {
                AppEvent::ServerStatus(s) => AppEvent::ServerStatus(crate::error::localize_status(s)),
                other => other,
            };
            if let Err(e) = app.emit(event.name(), event.payload()) {
                tracing::debug!(error = %e, event = event.name(), "cannot emit event to the webview");
            }
            let tray = app.try_state::<Tray>();
            match &event {
                AppEvent::QueueChanged(counts) => {
                    if let Some(t) = &tray {
                        t.set_pending(counts.pending);
                    }
                    if counts.pending > last_pending && !notify_scheduled.swap(true, Ordering::SeqCst) {
                        let (app, core, flag) = (app.clone(), core.clone(), notify_scheduled.clone());
                        tauri::async_runtime::spawn(async move {
                            tokio::time::sleep(NOTIFY_COALESCE).await;
                            flag.store(false, Ordering::SeqCst);
                            let pending = core.store.action_counts().map(|c| c.pending).unwrap_or(0);
                            if pending > 0 {
                                notify_new_pending(&app, &core, pending);
                            }
                        });
                    }
                    last_pending = counts.pending;
                }
                AppEvent::ServerStatus(status) => {
                    if let Some(t) = &tray {
                        t.set_paused(status.paused);
                    }
                }
                AppEvent::SettingsChanged(settings) => {
                    if let Some(t) = &tray {
                        t.set_paused(settings.server.paused);
                        t.set_language(settings.ui.language);
                    }
                    if let Some(u) = app.try_state::<crate::updater::UpdateService>() {
                        u.auto_check_changed(settings.updates.auto_check);
                    }
                    // The bot follows its own preferences only: saving the theme or the port
                    // must not restart a polling that was stopped on purpose (see
                    // `telegram_settings_changed`). An import calls `refresh` by itself.
                    if telegram_settings_changed(&mut last_telegram, &settings.telegram) {
                        let telegram = core.telegram.clone();
                        tauri::async_runtime::spawn(async move { telegram.refresh().await });
                    }
                }
                AppEvent::ActivityAdded(_) | AppEvent::Telegram(_) | AppEvent::TelegramLinked(_) => {}
            }
        }
    });
}

/// Whether the Telegram preferences differ from the last ones seen (which are updated).
fn telegram_settings_changed(last: &mut Option<TelegramSettings>, current: &TelegramSettings) -> bool {
    if last.as_ref() == Some(current) {
        return false;
    }
    *last = Some(current.clone());
    true
}

pub(crate) fn window_in_front(app: &AppHandle) -> bool {
    app.get_webview_window("main").is_some_and(|w| {
        w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false) && !w.is_minimized().unwrap_or(false)
    })
}

fn notify_new_pending(app: &AppHandle, core: &Core, pending: u64) {
    let Ok(settings) = core.store.get_settings() else { return };
    if !settings.notifications.enabled || window_in_front(app) {
        return;
    }
    let newest = core
        .store
        .list_actions(&ActionFilter { statuses: vec![ActionStatus::Pending], limit: Some(1), ..Default::default() })
        .ok()
        .and_then(|p| p.items.into_iter().next());
    let it = settings.ui.language == Language::It;
    let title = match (it, pending) {
        (true, 1) => "Nuova azione da approvare".to_owned(),
        (true, n) => format!("{n} azioni da approvare"),
        (false, 1) => "New action to approve".to_owned(),
        (false, n) => format!("{n} actions to approve"),
    };
    let body = match newest {
        Some(a) => match a.api_key_name {
            Some(k) if !k.is_empty() => format!("{} ({k})", a.summary),
            _ => a.summary,
        },
        None if it => "Apri FlussoMCP per decidere.".to_owned(),
        None => "Open FlussoMCP to decide.".to_owned(),
    };
    if let Err(e) = app.notification().builder().title(title).body(body).show() {
        tracing::debug!(error = %e, "cannot show the notification");
    }
}

/// Linux: a hidden window may have no tray icon to bring it back (GNOME without the
/// AppIndicator extension shows none, and building the icon still succeeds). Says once per run
/// that the app keeps running and how to reopen it.
#[cfg(target_os = "linux")]
pub fn notify_hidden_to_tray(app: &AppHandle, core: &Core) {
    static SHOWN: AtomicBool = AtomicBool::new(false);
    if SHOWN.swap(true, Ordering::SeqCst) {
        return;
    }
    let it = core.store.get_settings().map(|s| s.ui.language == Language::It).unwrap_or(true);
    let (title, body) = if it {
        (
            "FlussoMCP continua a funzionare",
            "La finestra è nascosta e il server MCP resta attivo. Riaprila dall'icona nella barra \
             di sistema o avviando di nuovo FlussoMCP dal menu delle applicazioni.",
        )
    } else {
        (
            "FlussoMCP keeps running",
            "The window is hidden and the MCP server stays on. Reopen it from the tray icon or by \
             launching FlussoMCP again from the applications menu.",
        )
    };
    if let Err(e) = app.notification().builder().title(title).body(body).show() {
        tracing::debug!(error = %e, "cannot show the notification");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_change_of_the_telegram_preferences_refreshes_the_bot() {
        let mut settings = flusso_core::models::Settings::default();
        let mut last = Some(settings.telegram.clone());
        // theme, port, pause... : the bot is left alone (it may be stopped on purpose)
        settings.server.paused = true;
        assert!(!telegram_settings_changed(&mut last, &settings.telegram));
        settings.telegram.enabled = !settings.telegram.enabled;
        assert!(telegram_settings_changed(&mut last, &settings.telegram));
        assert!(!telegram_settings_changed(&mut last, &settings.telegram), "told once");
        // nothing known yet (the settings could not be read at start): refresh
        assert!(telegram_settings_changed(&mut None, &settings.telegram));
    }
}
