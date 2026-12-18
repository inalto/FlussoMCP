//! Application events and a small broadcast bus.
//!
//! The engine and the shell publish [`AppEvent`]s; the Tauri shell subscribes and forwards
//! each one to the webview as the event named [`AppEvent::name`] with [`AppEvent::payload`].

use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use crate::models::{ActionCounts, ActivityEntry, ServerStatus, Settings, TelegramApprover, TelegramStatus};

/// Webview event names (see `EVENTS` in `src/lib/api/commands.ts`).
pub const EVENT_QUEUE_CHANGED: &str = "queue-changed";
pub const EVENT_ACTIVITY_ADDED: &str = "activity-added";
pub const EVENT_SERVER_STATUS: &str = "server-status";
pub const EVENT_SETTINGS_CHANGED: &str = "settings-changed";
pub const EVENT_TELEGRAM_STATUS: &str = "telegram-status";
pub const EVENT_TELEGRAM_LINKED: &str = "telegram-linked";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload", rename_all = "snake_case")]
pub enum AppEvent {
    /// Any change to the queue (new, decided, executed, expired action). Payload: fresh counts.
    QueueChanged(ActionCounts),
    ActivityAdded(ActivityEntry),
    ServerStatus(ServerStatus),
    SettingsChanged(Settings),
    /// Telegram connection, approvers, chats or link code changed.
    Telegram(TelegramStatus),
    /// An approver was linked with the one-time code.
    TelegramLinked(TelegramApprover),
}

impl AppEvent {
    /// Webview event name.
    pub fn name(&self) -> &'static str {
        match self {
            Self::QueueChanged(_) => EVENT_QUEUE_CHANGED,
            Self::ActivityAdded(_) => EVENT_ACTIVITY_ADDED,
            Self::ServerStatus(_) => EVENT_SERVER_STATUS,
            Self::SettingsChanged(_) => EVENT_SETTINGS_CHANGED,
            Self::Telegram(_) => EVENT_TELEGRAM_STATUS,
            Self::TelegramLinked(_) => EVENT_TELEGRAM_LINKED,
        }
    }

    /// Payload as JSON (what the webview listener receives).
    pub fn payload(&self) -> serde_json::Value {
        let v = match self {
            Self::QueueChanged(p) => serde_json::to_value(p),
            Self::ActivityAdded(p) => serde_json::to_value(p),
            Self::ServerStatus(p) => serde_json::to_value(p),
            Self::SettingsChanged(p) => serde_json::to_value(p),
            Self::Telegram(p) => serde_json::to_value(p),
            Self::TelegramLinked(p) => serde_json::to_value(p),
        };
        v.unwrap_or(serde_json::Value::Null)
    }
}

/// Cheaply cloneable broadcast bus. Publishing never blocks; slow subscribers may observe
/// `RecvError::Lagged` and should simply refresh their state.
#[derive(Debug, Clone)]
pub struct EventBus {
    tx: broadcast::Sender<AppEvent>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(256)
    }
}

impl EventBus {
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity.max(1));
        Self { tx }
    }

    /// Publishes to all current subscribers (no-op when there are none).
    pub fn publish(&self, event: AppEvent) {
        let _ = self.tx.send(event);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<AppEvent> {
        self.tx.subscribe()
    }

    pub fn subscriber_count(&self) -> usize {
        self.tx.receiver_count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn publish_and_receive() {
        let bus = EventBus::default();
        bus.publish(AppEvent::QueueChanged(ActionCounts::default())); // no subscriber: fine
        let mut rx = bus.subscribe();
        let counts = ActionCounts { pending: 3, ..Default::default() };
        bus.clone().publish(AppEvent::QueueChanged(counts));
        let ev = rx.recv().await.unwrap();
        assert_eq!(ev.name(), "queue-changed");
        assert_eq!(ev.payload()["pending"], 3);
    }
}
