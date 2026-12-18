//! SQLite store.
//!
//! [`Store`] wraps one `rusqlite::Connection` behind an `Arc<Mutex<_>>`: it is cheap to clone
//! and safe to share between threads and tasks. Every method is a short synchronous call
//! (a few queries, no network), so it is fine to call it directly from async code, as long as
//! no `.await` happens while a method runs (it never does: methods take closures, not futures).
//! Heavier operations (`config::backup_now`, `config::export_config` on huge databases,
//! `purge_*`) can be wrapped in `tokio::task::spawn_blocking` by the caller.
//!
//! The database runs in WAL mode with `foreign_keys = ON` and versioned migrations
//! (`PRAGMA user_version`). Seed data (builtin tags, default categories, default settings) is
//! inserted idempotently on every open.

mod actions;
mod activity;
mod api_keys;
mod folders;
mod guidelines;
mod mail;
mod settings;
mod tags;
mod telegram;
mod tools;

use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::{Arc, Mutex, MutexGuard};

use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::de::DeserializeOwned;

pub use actions::{INTERRUPTED_ERROR, RESTORED_NOTE};
pub(crate) use actions::{cancel_pending_of_key, void_unfinished_actions};
pub use api_keys::{API_KEY_PREFIX, ApiKeyRecord, hash_api_key};
pub use settings::{MAX_WAIT_SECONDS, keys as setting_keys};

// Row-level helpers used by `config` (import runs inside one store transaction).
pub(crate) use api_keys::insert_record as insert_api_key_record;
pub(crate) use folders::{get_folder_conn, insert_category, insert_folder};
pub(crate) use guidelines::insert_guideline;
pub(crate) use mail::{get_conn as get_account_conn, insert_account};
pub(crate) use settings::{read_settings as read_settings_conn, validate as settings_validate};
pub(crate) use telegram::upsert_imported_chat;
pub use telegram::{
    MAX_APPROVERS, MAX_PENDING_CHATS, NewTelegramMessage, NoticeItem, NoticeItemState, NoticeKind, TelegramNotice,
};
pub(crate) use tools::{insert_rule, upsert_tool_settings};

/// Writes every non-runtime setting (import).
pub(crate) fn write_settings(c: &Connection, s: &Settings) -> Result<()> {
    settings::write_pairs(c, &settings::settings_to_pairs(s, false))
}

use crate::error::{CoreError, Result};
use crate::models::*;
use crate::util::{Timestamp, ts_from_sql, ts_to_sql};

/// Current schema version (`PRAGMA user_version` after migrations).
pub const SCHEMA_VERSION: u32 = MIGRATIONS.len() as u32;

const MIGRATIONS: &[&str] = &[
    include_str!("migrations/0001_initial.sql"),
    include_str!("migrations/0002_telegram.sql"),
    include_str!("migrations/0003_telegram_labels.sql"),
];

/// Thread-safe, cheaply cloneable handle to the database.
#[derive(Clone)]
pub struct Store {
    inner: Arc<Inner>,
}

struct Inner {
    conn: Mutex<Connection>,
    path: Option<PathBuf>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store").field("path", &self.inner.path).finish()
    }
}

impl Store {
    /// Opens (creating if needed) the database file, applies migrations and seeds.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        Self::init(conn, Some(path.to_path_buf()))
    }

    /// Private in-memory database (tests, previews).
    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?, None)
    }

    fn init(mut conn: Connection, path: Option<PathBuf>) -> Result<Self> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        // journal_mode returns a row; in-memory databases answer "memory".
        let _mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
        // FULL: every commit is on disk before the call returns. With NORMAL a power loss could
        // roll an approved / executing action back to `pending` after its side effect already
        // happened, and it could then be approved a second time. The write volume is tiny.
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA synchronous = FULL;")?;
        migrate(&mut conn)?;
        seed(&mut conn)?;
        Ok(Self { inner: Arc::new(Inner { conn: Mutex::new(conn), path }) })
    }

    /// Database file path (`None` for in-memory stores).
    pub fn path(&self) -> Option<&Path> {
        self.inner.path.as_deref()
    }

    /// Current `PRAGMA user_version`.
    pub fn schema_version(&self) -> Result<u32> {
        self.with_conn(|c| Ok(c.query_row("PRAGMA user_version", [], |r| r.get(0))?))
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        // A panic while holding the lock cannot leave the connection in an invalid state
        // (transactions roll back on drop), so recovering from poisoning is safe.
        self.inner.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Runs `f` with the connection (no transaction).
    pub(crate) fn with_conn<R>(&self, f: impl FnOnce(&Connection) -> Result<R>) -> Result<R> {
        let conn = self.lock();
        f(&conn)
    }

    /// Runs `f` inside an IMMEDIATE transaction, committing on `Ok`.
    pub(crate) fn with_tx<R>(&self, f: impl FnOnce(&Transaction<'_>) -> Result<R>) -> Result<R> {
        let mut conn = self.lock();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    // ------------------------------------------------------------------ raw secrets (vault)

    /// Stores an already encrypted secret (used by `SecretVault`).
    pub fn put_secret_raw(&self, secret_ref: &str, nonce: &[u8], ciphertext: &[u8]) -> Result<()> {
        self.with_conn(|c| put_secret_raw_conn(c, secret_ref, nonce, ciphertext))
    }

    /// `(nonce, ciphertext)` of a secret.
    pub fn get_secret_raw(&self, secret_ref: &str) -> Result<Option<(Vec<u8>, Vec<u8>)>> {
        self.with_conn(|c| {
            Ok(c.query_row("SELECT nonce, ciphertext FROM secrets WHERE ref = ?1", [secret_ref], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?)
        })
    }

    /// Returns whether a row was deleted.
    pub fn delete_secret_raw(&self, secret_ref: &str) -> Result<bool> {
        self.with_conn(|c| Ok(c.execute("DELETE FROM secrets WHERE ref = ?1", [secret_ref])? > 0))
    }

    pub fn list_secret_refs(&self) -> Result<Vec<String>> {
        self.with_conn(|c| {
            let mut st = c.prepare("SELECT ref FROM secrets ORDER BY ref")?;
            let rows = st.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
            Ok(rows)
        })
    }
}

pub(crate) fn put_secret_raw_conn(c: &Connection, secret_ref: &str, nonce: &[u8], ciphertext: &[u8]) -> Result<()> {
    c.execute(
        "INSERT INTO secrets(ref, nonce, ciphertext, updated_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(ref) DO UPDATE SET nonce = excluded.nonce, ciphertext = excluded.ciphertext,
                                        updated_at = excluded.updated_at",
        params![secret_ref, nonce, ciphertext, ts_to_sql(&crate::util::now())],
    )?;
    Ok(())
}

fn migrate(conn: &mut Connection) -> Result<()> {
    let current: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if current > SCHEMA_VERSION {
        return Err(CoreError::UnsupportedFormat(format!(
            "database schema version {current} is newer than this app supports ({SCHEMA_VERSION})"
        )));
    }
    for (idx, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        let version = idx as u32 + 1;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Exclusive)?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", version)?;
        tx.commit()?;
        tracing::info!(version, "database migrated");
    }
    Ok(())
}

/// Inserts the builtin tags if missing (by id or name); keeps user edits of existing ones.
pub(crate) fn reseed_builtin_tags(c: &Connection) -> Result<()> {
    for (id, name, color, description) in [
        (TAG_EMAIL_ID, "email", "#0B6E79", "Strumenti e account di posta"),
        (TAG_FILE_ID, "file", "#4FC3CC", "Strumenti e cartelle di file"),
        (TAG_SYSTEM_ID, "sistema", "#64748B", "Strumenti di sistema di FlussoMCP"),
        (TAG_TELEGRAM_ID, "telegram", "#229ED9", "Strumenti e chat di Telegram"),
    ] {
        c.execute(
            "INSERT INTO tags(id, name, color, description, builtin) VALUES (?1, ?2, ?3, ?4, 1)
             ON CONFLICT DO NOTHING",
            params![id, name, color, description],
        )?;
        c.execute("UPDATE tags SET builtin = 1 WHERE id = ?1", [id])?;
    }
    Ok(())
}

fn seed(conn: &mut Connection) -> Result<()> {
    let tx = conn.transaction()?;
    reseed_builtin_tags(&tx)?;
    let seeded: Option<String> = tx
        .query_row("SELECT value FROM settings WHERE key = 'internal.categories_seeded'", [], |r| r.get(0))
        .optional()?;
    if seeded.is_none() {
        for (sort, (id, name, icon, color)) in [
            (CATEGORY_DOCUMENTS_ID, "Documenti", "file-text", "#0B6E79"),
            (CATEGORY_PROJECTS_ID, "Progetti", "folder-kanban", "#4FC3CC"),
            (CATEGORY_ARCHIVE_ID, "Archivio", "archive", "#64748B"),
        ]
        .into_iter()
        .enumerate()
        {
            tx.execute(
                "INSERT INTO categories(id, name, icon, color, sort) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT DO NOTHING",
                params![id, name, icon, color, sort as i64],
            )?;
        }
        tx.execute("INSERT INTO settings(key, value) VALUES ('internal.categories_seeded', 'true')", [])?;
    }
    settings::seed_defaults(&tx)?;
    tx.commit()?;
    Ok(())
}

// ------------------------------------------------------------------------- column helpers

fn conv_err<E: std::error::Error + Send + Sync + 'static>(row: &Row<'_>, col: &str, e: E) -> rusqlite::Error {
    let idx = row.as_ref().column_index(col).unwrap_or(0);
    rusqlite::Error::FromSqlConversionFailure(idx, Type::Text, Box::new(e))
}

pub(crate) fn col_ts(row: &Row<'_>, col: &str) -> rusqlite::Result<Timestamp> {
    let s: String = row.get(col)?;
    ts_from_sql(&s).map_err(|e| conv_err(row, col, e))
}

pub(crate) fn col_ts_opt(row: &Row<'_>, col: &str) -> rusqlite::Result<Option<Timestamp>> {
    let s: Option<String> = row.get(col)?;
    s.map(|s| ts_from_sql(&s).map_err(|e| conv_err(row, col, e))).transpose()
}

pub(crate) fn col_enum<T: FromStr<Err = CoreError>>(row: &Row<'_>, col: &str) -> rusqlite::Result<T> {
    let s: String = row.get(col)?;
    T::from_str(&s).map_err(|e| conv_err(row, col, e))
}

pub(crate) fn col_enum_opt<T: FromStr<Err = CoreError>>(row: &Row<'_>, col: &str) -> rusqlite::Result<Option<T>> {
    let s: Option<String> = row.get(col)?;
    s.map(|s| T::from_str(&s).map_err(|e| conv_err(row, col, e))).transpose()
}

pub(crate) fn col_json<T: DeserializeOwned>(row: &Row<'_>, col: &str) -> rusqlite::Result<T> {
    let s: String = row.get(col)?;
    serde_json::from_str(&s).map_err(|e| conv_err(row, col, e))
}

pub(crate) fn col_json_opt<T: DeserializeOwned>(row: &Row<'_>, col: &str) -> rusqlite::Result<Option<T>> {
    let s: Option<String> = row.get(col)?;
    s.map(|s| serde_json::from_str(&s).map_err(|e| conv_err(row, col, e))).transpose()
}

pub(crate) fn ts_opt_sql(t: &Option<Timestamp>) -> Option<String> {
    t.as_ref().map(ts_to_sql)
}

/// Escapes `%`, `_` and `\` for a `LIKE ... ESCAPE '\'` pattern and wraps it in `%`.
pub(crate) fn like_pattern(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('%');
    for c in s.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('%');
    out
}

/// Maps UNIQUE / PRIMARY KEY violations to [`CoreError::Conflict`] and FOREIGN KEY violations
/// to [`CoreError::InvalidInput`].
pub(crate) fn map_constraint(e: rusqlite::Error, what: &str) -> CoreError {
    if let rusqlite::Error::SqliteFailure(f, _) = &e {
        match f.extended_code.get() {
            rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE | rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY => {
                return CoreError::Conflict(format!("{what} already exists"));
            }
            rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY => {
                return CoreError::InvalidInput(format!("{what}: referenced item does not exist"));
            }
            _ => {}
        }
    }
    CoreError::Db(e)
}

pub(crate) fn clamp_limit(limit: Option<u32>) -> u32 {
    limit.unwrap_or(50).clamp(1, 500)
}

pub(crate) fn non_empty(value: &str, field: &str) -> Result<String> {
    let v = value.trim();
    if v.is_empty() {
        return Err(CoreError::InvalidInput(format!("{field} must not be empty")));
    }
    Ok(v.to_owned())
}

pub(crate) fn trim_opt(v: &Option<String>) -> Option<String> {
    v.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
}

#[cfg(test)]
pub(crate) mod test_util {
    use super::*;
    pub fn store() -> Store {
        Store::open_in_memory().expect("in-memory store")
    }
}

#[cfg(test)]
pub(crate) mod test_inputs {
    use crate::models::{FolderInput, MailAccountInput};

    pub use super::actions::tests::new_action;

    pub fn mail_input(name: &str) -> MailAccountInput {
        super::mail::tests::sample_input(name)
    }

    pub fn folder_input(name: &str) -> FolderInput {
        super::folders::tests::local_input(name, &std::env::temp_dir().to_string_lossy())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_are_idempotent_on_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db");
        let s = Store::open(&path).unwrap();
        assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);
        let tags = s.list_tags().unwrap().len();
        let cats = s.list_categories().unwrap().len();
        drop(s);
        let s = Store::open(&path).unwrap();
        assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);
        assert_eq!(s.list_tags().unwrap().len(), tags);
        assert_eq!(s.list_categories().unwrap().len(), cats);
        let mode: String = s.with_conn(|c| Ok(c.query_row("PRAGMA journal_mode", [], |r| r.get(0))?)).unwrap();
        assert_eq!(mode.to_lowercase(), "wal");
        let fk: i64 = s.with_conn(|c| Ok(c.query_row("PRAGMA foreign_keys", [], |r| r.get(0))?)).unwrap();
        assert_eq!(fk, 1);
    }

    /// A database at schema 1 with tags, taggings, rules, keys, actions and activity is
    /// migrated in place: nothing is lost and the new kinds are accepted.
    #[test]
    fn migrates_schema_1_keeping_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.db");
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch(MIGRATIONS[0]).unwrap();
            c.pragma_update(None, "user_version", 1).unwrap();
            c.execute_batch(
                "INSERT INTO tags(id, name, color, description, builtin) VALUES ('t1', 'lavoro', '#111111', NULL, 0);
                 INSERT INTO taggings(tag_id, target_kind, target_id) VALUES ('t1', 'tool', 'mail_send');
                 INSERT INTO taggings(tag_id, target_kind, target_id) VALUES ('t1', 'folder', 'f1');
                 INSERT INTO auto_rules(id, tool, api_key_id, resource_kind, resource_id, note, enabled, created_at, hits)
                   VALUES ('r1', 'mail_send', NULL, 'mail_account', 'a1', 'nota', 1, '2026-01-01T00:00:00.000Z', 7);
                 INSERT INTO api_keys(id, name, prefix, hash, scopes, created_at)
                   VALUES ('k1', 'Vecchia', 'fmcp_abcd', 'h', '{\"tools\":{\"mode\":\"all\"},\"mail_accounts\":{\"mode\":\"all\"},\"folders\":{\"mode\":\"all\"},\"allow_execute\":true,\"approval\":\"inherit\"}', '2026-01-01T00:00:00.000Z');
                 INSERT INTO actions(id, created_at, tool, args, summary, status, decided_by)
                   VALUES ('ac1', '2026-01-01T00:00:00.000Z', 'mail_send', '{}', 'Invia', 'done', 'user');
                 INSERT INTO activity(id, ts, kind, summary, ok) VALUES ('l1', '2026-01-01T00:00:00.000Z', 'system', 'Avvio', 1);",
            )
            .unwrap();
        }
        let s = Store::open(&path).unwrap();
        assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);
        assert_eq!(s.tags_for_target(TagTargetKind::Tool, "mail_send").unwrap(), vec!["t1"]);
        assert_eq!(s.tags_for_target(TagTargetKind::Folder, "f1").unwrap(), vec!["t1"]);
        let rules = s.list_auto_rules().unwrap();
        assert_eq!((rules.len(), rules[0].hits, rules[0].resource_kind), (1, 7, Some(ResourceKind::MailAccount)));
        let a = s.get_action("ac1").unwrap();
        assert_eq!((a.decided_by, a.decided_by_name), (Some(DecidedBy::User), None));
        let l = s.get_activity("l1").unwrap();
        assert_eq!((l.origin, l.actor), (None, None));
        // an existing key gets no Telegram permission
        let k = s.get_api_key("k1").unwrap();
        assert_eq!(k.scopes.telegram, TelegramScope::default());
        // the new kinds pass the rebuilt CHECK constraints
        s.set_tags_for_target(TagTargetKind::TelegramChat, "c1", &["t1".into(), TAG_TELEGRAM_ID.into()]).unwrap();
        s.with_conn(|c| {
            c.execute(
                "INSERT INTO auto_rules(id, tool, resource_kind, resource_id, enabled, created_at, hits)
                 VALUES ('r2', 'telegram_send_message', 'telegram_chat', 'c1', 1, '2026-01-01T00:00:00.000Z', 0)",
                [],
            )?;
            assert!(c.execute("INSERT INTO taggings(tag_id, target_kind, target_id) VALUES ('t1', 'nope', 'x')", []).is_err());
            let idx: i64 = c.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name IN ('taggings_target', 'auto_rules_tool')",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(idx, 2);
            Ok(())
        })
        .unwrap();
        assert!(s.get_tag(TAG_TELEGRAM_ID).unwrap().builtin);
        assert_eq!(s.get_settings().unwrap().telegram, TelegramSettings::default());
    }

    /// A user tag already named `telegram` stays the user's: no builtin is forced over it.
    #[test]
    fn telegram_tag_does_not_replace_a_user_tag() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.db");
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch(MIGRATIONS[0]).unwrap();
            c.pragma_update(None, "user_version", 1).unwrap();
            c.execute("INSERT INTO tags(id, name, color, builtin) VALUES ('mine', 'telegram', '#000000', 0)", [])
                .unwrap();
        }
        let s = Store::open(&path).unwrap();
        assert!(s.get_tag(TAG_TELEGRAM_ID).is_err());
        assert!(!s.get_tag("mine").unwrap().builtin);
    }

    #[test]
    fn newer_schema_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db");
        drop(Store::open(&path).unwrap());
        let c = Connection::open(&path).unwrap();
        c.pragma_update(None, "user_version", SCHEMA_VERSION + 1).unwrap();
        drop(c);
        assert!(matches!(Store::open(&path), Err(CoreError::UnsupportedFormat(_))));
    }

    #[test]
    fn seed_data_present() {
        let s = test_util::store();
        let names: Vec<String> = s.list_tags().unwrap().into_iter().map(|t| t.name).collect();
        assert!(names.contains(&"email".to_string()));
        assert!(names.contains(&"file".to_string()));
        assert!(names.contains(&"sistema".to_string()));
        assert!(names.contains(&"telegram".to_string()));
        let cats: Vec<String> = s.list_categories().unwrap().into_iter().map(|c| c.name).collect();
        assert_eq!(cats, vec!["Documenti", "Progetti", "Archivio"]);
        assert_eq!(s.get_settings().unwrap(), Settings::default());
    }

    #[test]
    fn deleted_default_category_is_not_reseeded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db");
        let s = Store::open(&path).unwrap();
        s.delete_category(CATEGORY_ARCHIVE_ID).unwrap();
        drop(s);
        let s = Store::open(&path).unwrap();
        assert_eq!(s.list_categories().unwrap().len(), 2);
    }

    #[test]
    fn raw_secrets() {
        let s = test_util::store();
        s.put_secret_raw("a", b"n", b"c").unwrap();
        s.put_secret_raw("a", b"n2", b"c2").unwrap();
        assert_eq!(s.get_secret_raw("a").unwrap(), Some((b"n2".to_vec(), b"c2".to_vec())));
        assert_eq!(s.list_secret_refs().unwrap(), vec!["a"]);
        assert!(s.delete_secret_raw("a").unwrap());
        assert!(!s.delete_secret_raw("a").unwrap());
    }

    #[test]
    fn like_escaping() {
        assert_eq!(like_pattern("a%b_c\\"), "%a\\%b\\_c\\\\%");
    }
}
