//! Typed settings over the `settings(key, value JSON)` table.

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

use super::Store;
use crate::error::{CoreError, Result};
use crate::models::{AutoApprove, Settings, SettingsPatch};

/// Keys of the `settings` table (DESIGN.md section 4).
pub mod keys {
    pub const SERVER_PORT: &str = "server.port";
    pub const SERVER_BIND_LAN: &str = "server.bind_lan";
    pub const SERVER_PAUSED: &str = "server.paused";
    pub const APPROVAL_WAIT_SECONDS: &str = "approval.wait_seconds";
    pub const APPROVAL_EXPIRE_HOURS: &str = "approval.expire_hours";
    pub const APPROVAL_AUTO_ALL_UNTIL: &str = "approval.auto_all_until";
    pub const UI_THEME: &str = "ui.theme";
    pub const UI_LANGUAGE: &str = "ui.language";
    pub const BACKUP_AUTO: &str = "backup.auto";
    pub const BACKUP_KEEP: &str = "backup.keep";
    pub const APP_CLOSE_TO_TRAY: &str = "app.close_to_tray";
    pub const NOTIFICATIONS_ENABLED: &str = "notifications.enabled";
    pub const UPDATES_AUTO_CHECK: &str = "updates.auto_check";
    pub const UPDATES_SKIPPED_VERSION: &str = "updates.skipped_version";
    pub const TELEGRAM_ENABLED: &str = "telegram.enabled";
    pub const TELEGRAM_DETAIL: &str = "telegram.detail";
    pub const TELEGRAM_NOTIFY_UPDATES: &str = "telegram.notify_updates";
    pub const TELEGRAM_RETENTION_DAYS: &str = "telegram.retention_days";
    /// Next `getUpdates` offset (runtime state, never exported).
    pub const INTERNAL_TELEGRAM_OFFSET: &str = "internal.telegram.offset";
    /// Identity of the configured bot (`TelegramBot` JSON; runtime state, never exported).
    pub const INTERNAL_TELEGRAM_BOT: &str = "internal.telegram.bot";
    /// `true` after an import or a restore: the user must review approvers and chats.
    pub const INTERNAL_TELEGRAM_REVIEW: &str = "internal.telegram.review";
    /// Prefix of keys reserved for internal bookkeeping (never exported).
    pub const INTERNAL_PREFIX: &str = "internal.";
}

/// Max value of `approval.wait_seconds`: the engine never holds a tool call longer than 45 s
/// (below the 60 s timeout of common MCP clients), see `flusso_engine::MAX_CALL_WAIT`.
pub const MAX_WAIT_SECONDS: u32 = 45;

fn to_json<T: serde::Serialize>(v: T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

/// Flattens settings into `(key, value)` pairs. Runtime switches are included only if
/// `include_runtime` (`server.paused`, `approval.auto_all_until`).
pub(crate) fn settings_to_pairs(s: &Settings, include_runtime: bool) -> Vec<(&'static str, Value)> {
    let mut v = vec![
        (keys::SERVER_PORT, to_json(s.server.port)),
        (keys::SERVER_BIND_LAN, to_json(s.server.bind_lan)),
        (keys::APPROVAL_WAIT_SECONDS, to_json(s.approval.wait_seconds)),
        (keys::APPROVAL_EXPIRE_HOURS, to_json(s.approval.expire_hours)),
        (keys::UI_THEME, to_json(s.ui.theme)),
        (keys::UI_LANGUAGE, to_json(s.ui.language)),
        (keys::BACKUP_AUTO, to_json(s.backup.auto)),
        (keys::BACKUP_KEEP, to_json(s.backup.keep)),
        (keys::APP_CLOSE_TO_TRAY, to_json(s.app.close_to_tray)),
        (keys::NOTIFICATIONS_ENABLED, to_json(s.notifications.enabled)),
        (keys::UPDATES_AUTO_CHECK, to_json(s.updates.auto_check)),
        (keys::UPDATES_SKIPPED_VERSION, to_json(&s.updates.skipped_version)),
        (keys::TELEGRAM_ENABLED, to_json(s.telegram.enabled)),
        (keys::TELEGRAM_DETAIL, to_json(s.telegram.detail)),
        (keys::TELEGRAM_NOTIFY_UPDATES, to_json(s.telegram.notify_updates)),
        (keys::TELEGRAM_RETENTION_DAYS, to_json(s.telegram.retention_days)),
    ];
    if include_runtime {
        v.push((keys::SERVER_PAUSED, to_json(s.server.paused)));
        v.push((keys::APPROVAL_AUTO_ALL_UNTIL, to_json(s.approval.auto_all_until)));
    }
    v
}

fn apply_pair(s: &mut Settings, key: &str, value: Value) -> std::result::Result<(), serde_json::Error> {
    use serde_json::from_value as fv;
    match key {
        keys::SERVER_PORT => s.server.port = fv(value)?,
        keys::SERVER_BIND_LAN => s.server.bind_lan = fv(value)?,
        keys::SERVER_PAUSED => s.server.paused = fv(value)?,
        keys::APPROVAL_WAIT_SECONDS => s.approval.wait_seconds = fv(value)?,
        keys::APPROVAL_EXPIRE_HOURS => s.approval.expire_hours = fv(value)?,
        keys::APPROVAL_AUTO_ALL_UNTIL => s.approval.auto_all_until = fv(value)?,
        keys::UI_THEME => s.ui.theme = fv(value)?,
        keys::UI_LANGUAGE => s.ui.language = fv(value)?,
        keys::BACKUP_AUTO => s.backup.auto = fv(value)?,
        keys::BACKUP_KEEP => s.backup.keep = fv(value)?,
        keys::APP_CLOSE_TO_TRAY => s.app.close_to_tray = fv(value)?,
        keys::NOTIFICATIONS_ENABLED => s.notifications.enabled = fv(value)?,
        keys::UPDATES_AUTO_CHECK => s.updates.auto_check = fv(value)?,
        keys::UPDATES_SKIPPED_VERSION => s.updates.skipped_version = fv(value)?,
        keys::TELEGRAM_ENABLED => s.telegram.enabled = fv(value)?,
        keys::TELEGRAM_DETAIL => s.telegram.detail = fv(value)?,
        keys::TELEGRAM_NOTIFY_UPDATES => s.telegram.notify_updates = fv(value)?,
        keys::TELEGRAM_RETENTION_DAYS => s.telegram.retention_days = fv(value)?,
        _ => {}
    }
    Ok(())
}

pub(crate) fn seed_defaults(c: &Connection) -> Result<()> {
    for (k, v) in settings_to_pairs(&Settings::default(), true) {
        c.execute(
            "INSERT INTO settings(key, value) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
            params![k, v.to_string()],
        )?;
    }
    Ok(())
}

pub(crate) fn read_settings(c: &Connection) -> Result<Settings> {
    let mut s = Settings::default();
    let mut st = c.prepare("SELECT key, value FROM settings")?;
    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (k, raw) = row?;
        let parsed = serde_json::from_str::<Value>(&raw).and_then(|v| apply_pair(&mut s, &k, v));
        if let Err(e) = parsed {
            // Keep the default for a corrupted value instead of failing the whole app.
            tracing::warn!(key = %k, error = %e, "invalid setting value, using default");
        }
    }
    // Older versions allowed up to 120 s: clamp so later updates still validate.
    s.approval.wait_seconds = s.approval.wait_seconds.min(MAX_WAIT_SECONDS);
    Ok(s)
}

pub(crate) fn write_pairs(c: &Connection, pairs: &[(&str, Value)]) -> Result<()> {
    for (k, v) in pairs {
        c.execute(
            "INSERT INTO settings(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![k, v.to_string()],
        )?;
    }
    Ok(())
}

/// Validates a full settings value (used by `update_settings` and imports).
pub(crate) fn validate(s: &Settings) -> Result<()> {
    let bad = |m: &str| Err(CoreError::InvalidInput(m.to_owned()));
    if s.server.port < 1024 {
        return bad("server.port must be between 1024 and 65535");
    }
    if s.approval.wait_seconds > MAX_WAIT_SECONDS {
        return bad("approval.wait_seconds must be between 0 and 45");
    }
    if !(1..=720).contains(&s.approval.expire_hours) {
        return bad("approval.expire_hours must be between 1 and 720");
    }
    if !(1..=365).contains(&s.backup.keep) {
        return bad("backup.keep must be between 1 and 365");
    }
    if let Some(v) = &s.updates.skipped_version
        && !valid_skipped_version(v)
    {
        return bad("updates.skipped_version is not a valid version");
    }
    if !(1..=365).contains(&s.telegram.retention_days) {
        return bad("telegram.retention_days must be between 1 and 365");
    }
    Ok(())
}

/// A skipped version is a short version string such as `0.2.0` or `1.0.0-beta.1`.
fn valid_skipped_version(v: &str) -> bool {
    !v.is_empty() && v.len() <= 64 && v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'))
}

impl Store {
    /// All settings (defaults for missing or invalid values).
    pub fn get_settings(&self) -> Result<Settings> {
        self.with_conn(read_settings)
    }

    /// Applies a partial update after validation and returns the new settings.
    pub fn update_settings(&self, patch: &SettingsPatch) -> Result<Settings> {
        self.with_tx(|tx| {
            let mut s = read_settings(tx)?;
            if let Some(v) = patch.server_port {
                s.server.port = v;
            }
            if let Some(v) = patch.server_bind_lan {
                s.server.bind_lan = v;
            }
            if let Some(v) = patch.approval_wait_seconds {
                s.approval.wait_seconds = v;
            }
            if let Some(v) = patch.approval_expire_hours {
                s.approval.expire_hours = v;
            }
            if let Some(v) = patch.ui_theme {
                s.ui.theme = v;
            }
            if let Some(v) = patch.ui_language {
                s.ui.language = v;
            }
            if let Some(v) = patch.backup_auto {
                s.backup.auto = v;
            }
            if let Some(v) = patch.backup_keep {
                s.backup.keep = v;
            }
            if let Some(v) = patch.app_close_to_tray {
                s.app.close_to_tray = v;
            }
            if let Some(v) = patch.notifications_enabled {
                s.notifications.enabled = v;
            }
            if let Some(v) = patch.updates_auto_check {
                s.updates.auto_check = v;
            }
            if let Some(v) = patch.telegram_enabled {
                s.telegram.enabled = v;
            }
            if let Some(v) = patch.telegram_detail {
                s.telegram.detail = v;
            }
            if let Some(v) = patch.telegram_notify_updates {
                s.telegram.notify_updates = v;
            }
            if let Some(v) = patch.telegram_retention_days {
                s.telegram.retention_days = v;
            }
            validate(&s)?;
            write_pairs(tx, &settings_to_pairs(&s, false))?;
            Ok(s)
        })
    }

    /// Pauses / resumes the MCP server (setting only; the engine reacts).
    pub fn set_server_paused(&self, paused: bool) -> Result<Settings> {
        self.with_tx(|tx| {
            write_pairs(tx, &[(keys::SERVER_PAUSED, Value::Bool(paused))])?;
            read_settings(tx)
        })
    }

    /// Sets the global auto-approve switch.
    pub fn set_auto_approve(&self, value: AutoApprove) -> Result<Settings> {
        self.with_tx(|tx| {
            write_pairs(tx, &[(keys::APPROVAL_AUTO_ALL_UNTIL, to_json(value))])?;
            read_settings(tx)
        })
    }

    /// Records the release the user chose to skip (`None` = announce every new release again).
    pub fn set_skipped_update_version(&self, version: Option<&str>) -> Result<Settings> {
        self.with_tx(|tx| {
            let mut s = read_settings(tx)?;
            s.updates.skipped_version = version.map(str::to_owned);
            validate(&s)?;
            write_pairs(tx, &[(keys::UPDATES_SKIPPED_VERSION, to_json(&s.updates.skipped_version))])?;
            Ok(s)
        })
    }

    /// Raw JSON value of any key (also custom keys such as `internal.*`).
    pub fn get_setting_value(&self, key: &str) -> Result<Option<Value>> {
        self.with_conn(|c| {
            let raw: Option<String> =
                c.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0)).optional()?;
            Ok(raw.map(|r| serde_json::from_str(&r)).transpose()?)
        })
    }

    /// Writes a raw JSON value. Known keys are validated by re-reading the typed settings.
    pub fn set_setting_value(&self, key: &str, value: &Value) -> Result<()> {
        self.with_tx(|tx| {
            if settings_to_pairs(&Settings::default(), true).iter().any(|(k, _)| *k == key) {
                let mut s = read_settings(tx)?;
                apply_pair(&mut s, key, value.clone())
                    .map_err(|e| CoreError::InvalidInput(format!("invalid value for {key}: {e}")))?;
                validate(&s)?;
            }
            write_pairs(tx, &[(key, value.clone())])
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AutoApproveDuration, TelegramDetail, TelegramSettings, Theme};
    use crate::store::test_util::store;

    #[test]
    fn telegram_preferences() {
        let s = store();
        assert_eq!(s.get_settings().unwrap().telegram, TelegramSettings::default());
        let st = s
            .update_settings(&SettingsPatch {
                telegram_enabled: Some(false),
                telegram_detail: Some(TelegramDetail::Preview),
                telegram_notify_updates: Some(true),
                telegram_retention_days: Some(7),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            st.telegram,
            TelegramSettings {
                enabled: false,
                detail: TelegramDetail::Preview,
                notify_updates: true,
                retention_days: 7
            }
        );
        assert_eq!(s.get_settings().unwrap(), st);
        for bad in [0, 366] {
            assert!(
                s.update_settings(&SettingsPatch { telegram_retention_days: Some(bad), ..Default::default() }).is_err()
            );
        }
        assert_eq!(s.get_settings().unwrap().telegram.retention_days, 7);
    }

    #[test]
    fn update_and_validate() {
        let s = store();
        let out = s
            .update_settings(&SettingsPatch {
                server_port: Some(8123),
                ui_theme: Some(Theme::Dark),
                approval_wait_seconds: Some(45),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(out.server.port, 8123);
        assert_eq!(s.get_settings().unwrap(), out);
        assert!(s.update_settings(&SettingsPatch { approval_wait_seconds: Some(46), ..Default::default() }).is_err());
        assert!(s.update_settings(&SettingsPatch { server_port: Some(80), ..Default::default() }).is_err());
        assert_eq!(s.get_settings().unwrap().server.port, 8123, "failed update leaves state unchanged");
    }

    #[test]
    fn runtime_switches() {
        let s = store();
        assert!(s.set_server_paused(true).unwrap().server.paused);
        let now = crate::util::now();
        let st = s.set_auto_approve(AutoApproveDuration::Minutes15.resolve(now)).unwrap();
        assert!(st.approval.auto_all_until.is_active(now));
        assert!(!st.approval.auto_all_until.is_active(now + chrono::Duration::minutes(16)));
        let st = s.set_auto_approve(AutoApprove::Forever).unwrap();
        assert_eq!(st.approval.auto_all_until, AutoApprove::Forever);
        assert_eq!(s.get_setting_value(keys::APPROVAL_AUTO_ALL_UNTIL).unwrap(), Some(Value::from("forever")));
    }

    #[test]
    fn update_settings_defaults_and_skip() {
        let s = store();
        let st = s.get_settings().unwrap();
        assert!(st.updates.auto_check);
        assert_eq!(st.updates.skipped_version, None);
        let st = s.update_settings(&SettingsPatch { updates_auto_check: Some(false), ..Default::default() }).unwrap();
        assert!(!st.updates.auto_check);
        let st = s.set_skipped_update_version(Some("0.2.0")).unwrap();
        assert_eq!(st.updates.skipped_version.as_deref(), Some("0.2.0"));
        assert_eq!(s.get_settings().unwrap().updates.skipped_version.as_deref(), Some("0.2.0"));
        assert!(s.set_skipped_update_version(Some("0.2.0; rm -rf")).is_err());
        assert!(s.set_skipped_update_version(Some("")).is_err());
        assert_eq!(s.set_skipped_update_version(None).unwrap().updates.skipped_version, None);
        // older exports have no `updates` group
        let mut v = serde_json::to_value(Settings::default()).unwrap();
        v.as_object_mut().unwrap().remove("updates");
        let old: Settings = serde_json::from_value(v).unwrap();
        assert_eq!(old.updates, crate::models::UpdateSettings::default());
    }

    #[test]
    fn raw_values() {
        let s = store();
        s.set_setting_value("internal.last_backup", &Value::from("x")).unwrap();
        assert_eq!(s.get_setting_value("internal.last_backup").unwrap(), Some(Value::from("x")));
        assert!(s.set_setting_value(keys::BACKUP_KEEP, &Value::from(0)).is_err());
        assert!(s.set_setting_value(keys::BACKUP_KEEP, &Value::from("x")).is_err());
        s.set_setting_value(keys::BACKUP_KEEP, &Value::from(3)).unwrap();
        assert_eq!(s.get_settings().unwrap().backup.keep, 3);
        // a corrupted row falls back to the default
        s.with_conn(|c| Ok(c.execute("UPDATE settings SET value = 'nope' WHERE key = 'ui.theme'", [])?)).unwrap();
        assert_eq!(s.get_settings().unwrap().ui.theme, Theme::System);
    }
}
