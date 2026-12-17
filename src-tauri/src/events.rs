//! Forwards [`AppEvent`]s from the core bus to the webview, keeps the tray in sync and shows
//! a native notification when a new action waits for approval while the window is not in
//! front.

use std::sync::Arc;

use flusso_core::AppEvent;
use flusso_core::models::{ActionFilter, ActionStatus, Language};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;
use tokio::sync::broadcast::error::RecvError;

use crate::state::Core;
use crate::tray::Tray;

/// Spawns the forwarding task (runs for the whole life of the app).
pub fn spawn_forwarder(app: AppHandle, core: Arc<Core>) {
    let mut rx = core.engine.events().subscribe();
    tauri::async_runtime::spawn(async move {
        let mut last_pending = core.store.action_counts().map(|c| c.pending).unwrap_or(0);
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
            if let Err(e) = app.emit(event.name(), event.payload()) {
                tracing::debug!(error = %e, event = event.name(), "cannot emit event to the webview");
            }
            let tray = app.try_state::<Tray>();
            match &event {
                AppEvent::QueueChanged(counts) => {
                    if let Some(t) = &tray {
                        t.set_pending(counts.pending);
                    }
                    if counts.pending > last_pending {
                        notify_new_pending(&app, &core, counts.pending);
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
                }
                AppEvent::ActivityAdded(_) => {}
            }
        }
    });
}

fn window_in_front(app: &AppHandle) -> bool {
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
