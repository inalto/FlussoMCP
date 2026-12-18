//! Telegram: approvers, known chats, stored messages and approval notices (DESIGN.md 11.2).
//!
//! Nothing here talks to Telegram: the polling service (`flusso-telegram`) and the engine
//! tools record what they see and send. The bot token is not in these tables (vault only).

use std::collections::HashSet;

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::Value;

use super::mail::delete_resource_rules;
use super::settings::{keys, write_pairs};
use super::tags::{delete_target_tags, load_tag_map, load_target_tags};
use super::{Store, clamp_limit, col_enum, col_ts, col_ts_opt, map_constraint, ts_opt_sql};
use crate::error::{CoreError, Result};
use crate::models::{
    ApiKeyScopes, Page, ResourceKind, Selector, TELEGRAM_SECRET_REF, TagTargetKind, TelegramApprover, TelegramBot,
    TelegramChat, TelegramChatAccess, TelegramChatKind, TelegramDetail, TelegramDirection, TelegramMessage,
    TelegramMessageKind,
};
use crate::util::{Timestamp, new_id, now, ts_to_sql};

/// At most this many approvers can be linked.
pub const MAX_APPROVERS: usize = 5;
/// At most this many chats wait for a decision of the user (the oldest are dropped).
pub const MAX_PENDING_CHATS: usize = 100;

// ------------------------------------------------------------------------------- approvers

const APPROVER_COLS: &str = "id, tg_user_id, tg_chat_id, name, username, linked_at, last_seen_at";

fn row_to_approver(r: &Row<'_>) -> rusqlite::Result<TelegramApprover> {
    Ok(TelegramApprover {
        id: r.get("id")?,
        tg_user_id: r.get("tg_user_id")?,
        tg_chat_id: r.get("tg_chat_id")?,
        name: r.get("name")?,
        username: r.get("username")?,
        linked_at: col_ts(r, "linked_at")?,
        last_seen_at: col_ts_opt(r, "last_seen_at")?,
    })
}

// ----------------------------------------------------------------------------------- chats

const CHAT_SELECT: &str =
    "SELECT c.id, c.tg_chat_id, c.kind, c.title, c.current_title, c.username, c.access, c.bot_present,
        c.first_seen_at, c.last_message_at,
        EXISTS(SELECT 1 FROM telegram_approvers a WHERE a.tg_chat_id = c.tg_chat_id) AS is_approver,
        (SELECT COUNT(*) FROM telegram_messages m WHERE m.chat_id = c.id) AS message_count
    FROM telegram_chats c";

fn row_to_chat(r: &Row<'_>) -> rusqlite::Result<TelegramChat> {
    let title: String = r.get("title")?;
    Ok(TelegramChat {
        id: r.get("id")?,
        tg_chat_id: r.get("tg_chat_id")?,
        kind: col_enum(r, "kind")?,
        live_title: r.get::<_, Option<String>>("current_title")?.filter(|live| *live != title),
        title,
        username: r.get("username")?,
        access: col_enum(r, "access")?,
        is_approver: r.get("is_approver")?,
        bot_present: r.get("bot_present")?,
        first_seen_at: col_ts(r, "first_seen_at")?,
        last_message_at: col_ts_opt(r, "last_message_at")?,
        message_count: r.get::<_, i64>("message_count")?.max(0) as u64,
        tag_ids: Vec::new(),
    })
}

fn get_chat_conn(c: &Connection, id: &str) -> Result<TelegramChat> {
    let mut chat = c
        .query_row(&format!("{CHAT_SELECT} WHERE c.id = ?1"), [id], row_to_chat)
        .optional()?
        .ok_or_else(|| CoreError::not_found("telegram chat", id))?;
    chat.tag_ids = load_target_tags(c, TagTargetKind::TelegramChat, id)?;
    Ok(chat)
}

fn find_chat_conn(c: &Connection, tg_chat_id: i64) -> Result<Option<TelegramChat>> {
    let id: Option<String> =
        c.query_row("SELECT id FROM telegram_chats WHERE tg_chat_id = ?1", [tg_chat_id], |r| r.get(0)).optional()?;
    id.map(|id| get_chat_conn(c, &id)).transpose()
}

/// Every known chat: allowed first, then pending, then blocked; by title inside each group.
fn list_chats_conn(c: &Connection) -> Result<Vec<TelegramChat>> {
    let mut st = c.prepare(&format!(
        "{CHAT_SELECT} ORDER BY CASE c.access WHEN 'allowed' THEN 0 WHEN 'pending' THEN 1 ELSE 2 END,
                  c.title COLLATE NOCASE, c.id"
    ))?;
    let mut chats = st.query_map([], row_to_chat)?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut tags = load_tag_map(c, TagTargetKind::TelegramChat)?;
    for chat in &mut chats {
        chat.tag_ids = tags.remove(&chat.id).unwrap_or_default();
    }
    Ok(chats)
}

/// Removes the given chat ids from the Telegram selector of every key.
fn remove_chats_from_scopes(c: &Connection, chat_ids: &[String]) -> Result<()> {
    let mut st = c.prepare("SELECT id, scopes FROM api_keys")?;
    let rows = st
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, raw) in rows {
        let Ok(mut scopes) = serde_json::from_str::<ApiKeyScopes>(&raw) else { continue };
        let Selector::Only(ids) = &mut scopes.telegram.chats else { continue };
        let before = ids.len();
        ids.retain(|x| !chat_ids.contains(x));
        if ids.len() != before {
            c.execute("UPDATE api_keys SET scopes = ?2 WHERE id = ?1", params![id, serde_json::to_string(&scopes)?])?;
        }
    }
    Ok(())
}

fn forget_chat_conn(c: &Connection, id: &str) -> Result<()> {
    c.execute("DELETE FROM telegram_chats WHERE id = ?1", [id])?;
    delete_target_tags(c, TagTargetKind::TelegramChat, id)?;
    delete_resource_rules(c, ResourceKind::TelegramChat, id)?;
    remove_chats_from_scopes(c, &[id.to_owned()])
}

/// Import: creates the chat or updates an existing one with the same Telegram id. An imported
/// `allowed` chat arrives as `pending` (it must be allowed again on this installation) unless
/// it is already allowed here; `blocked` stays blocked. Returns the local id.
pub(crate) fn upsert_imported_chat(
    c: &Connection,
    id: &str,
    tg_chat_id: i64,
    kind: TelegramChatKind,
    title: &str,
    username: Option<&str>,
    access: TelegramChatAccess,
) -> Result<String> {
    let ts = ts_to_sql(&now());
    if let Some(local) = find_chat_conn(c, tg_chat_id)? {
        if access == TelegramChatAccess::Blocked && local.access != TelegramChatAccess::Blocked {
            c.execute("UPDATE telegram_chats SET access = 'blocked', allowed_at = NULL WHERE id = ?1", [&local.id])?;
            c.execute("DELETE FROM telegram_messages WHERE chat_id = ?1", [&local.id])?;
        }
        return Ok(local.id);
    }
    let access = if access == TelegramChatAccess::Blocked { access } else { TelegramChatAccess::Pending };
    let taken: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM telegram_chats WHERE id = ?1)", [id], |r| r.get(0))?;
    let id = if taken { new_id() } else { id.to_owned() };
    c.execute(
        "INSERT INTO telegram_chats(id, tg_chat_id, kind, title, username, access, bot_present, first_seen_at, last_seen_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, ?7, ?7)",
        params![id, tg_chat_id, kind.as_str(), title, username, access.as_str(), ts],
    )?;
    Ok(id)
}

/// Removes everything about Telegram: token, approvers, chats, messages, notices, the tags
/// and rules of the chats, their ids in the key scopes and the runtime state.
fn delete_all_telegram(c: &Connection) -> Result<()> {
    let mut st = c.prepare("SELECT id FROM telegram_chats")?;
    let ids = st.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
    drop(st);
    c.execute("DELETE FROM telegram_notices", [])?;
    c.execute("DELETE FROM telegram_approvers", [])?;
    c.execute("DELETE FROM telegram_chats", [])?;
    c.execute("DELETE FROM taggings WHERE target_kind = 'telegram_chat'", [])?;
    c.execute("DELETE FROM auto_rules WHERE resource_kind = 'telegram_chat'", [])?;
    remove_chats_from_scopes(c, &ids)?;
    c.execute("DELETE FROM secrets WHERE ref = ?1", [TELEGRAM_SECRET_REF])?;
    c.execute(
        "DELETE FROM settings WHERE key IN (?1, ?2, ?3)",
        params![keys::INTERNAL_TELEGRAM_OFFSET, keys::INTERNAL_TELEGRAM_BOT, keys::INTERNAL_TELEGRAM_REVIEW],
    )?;
    Ok(())
}

// -------------------------------------------------------------------------------- messages

/// A message to store (only for chats that are `allowed` when it arrives).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTelegramMessage {
    pub chat_id: String,
    pub tg_message_id: i64,
    pub direction: TelegramDirection,
    pub sender_tg_id: Option<i64>,
    pub sender_name: Option<String>,
    pub sender_username: Option<String>,
    pub sender_is_bot: bool,
    pub kind: TelegramMessageKind,
    pub text: String,
    pub date: Timestamp,
    pub reply_to_tg_message_id: Option<i64>,
    pub action_id: Option<String>,
}

const MESSAGE_SELECT: &str = "SELECT m.id, m.chat_id, m.tg_message_id, m.direction, m.kind, m.sender_name,
        m.sender_username, m.sender_is_bot, m.text, m.date, m.action_id,
        (SELECT r.id FROM telegram_messages r
          WHERE r.chat_id = m.chat_id AND r.tg_message_id = m.reply_to_tg_message_id) AS reply_to_id
    FROM telegram_messages m";

fn row_to_message(r: &Row<'_>) -> rusqlite::Result<TelegramMessage> {
    Ok(TelegramMessage {
        id: r.get("id")?,
        chat_id: r.get("chat_id")?,
        tg_message_id: r.get("tg_message_id")?,
        direction: col_enum(r, "direction")?,
        kind: col_enum(r, "kind")?,
        sender_name: r.get("sender_name")?,
        sender_username: r.get("sender_username")?,
        sender_is_bot: r.get("sender_is_bot")?,
        text: r.get("text")?,
        date: col_ts(r, "date")?,
        reply_to_id: r.get("reply_to_id")?,
        action_id: r.get("action_id")?,
    })
}

// --------------------------------------------------------------------------------- notices

/// Shape of an approval message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NoticeKind {
    /// One action with its own card.
    Single,
    /// Several actions, one numbered row each.
    List,
}
crate::util::str_enum!(NoticeKind { Single => "single", List => "list" });

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NoticeItemState {
    Open,
    /// Waiting for the second tap on an irreversible action.
    Confirming,
    Closed,
}
crate::util::str_enum!(NoticeItemState { Open => "open", Confirming => "confirming", Closed => "closed" });

/// One action inside an approval message, with the nonce carried by its buttons.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeItem {
    pub action_id: String,
    pub position: u32,
    pub nonce: String,
    pub state: NoticeItemState,
    pub confirm_until: Option<Timestamp>,
}

/// One approval message sent to one approver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelegramNotice {
    pub id: String,
    pub approver_id: String,
    pub tg_chat_id: i64,
    pub tg_message_id: i64,
    pub kind: NoticeKind,
    /// Detail level the message was written with (it never gains detail afterwards).
    pub detail: TelegramDetail,
    /// Language code the message was written in (`it`, `en`).
    pub language: String,
    /// The message on Telegram no longer matches the state: it needs an edit.
    pub dirty: bool,
    /// When the first edit failed, while edits keep failing.
    pub dirty_since: Option<Timestamp>,
    pub created_at: Timestamp,
    pub closed_at: Option<Timestamp>,
    /// By position.
    pub items: Vec<NoticeItem>,
}

const NOTICE_COLS: &str =
    "id, approver_id, tg_chat_id, tg_message_id, kind, detail, language, dirty, dirty_since, created_at, closed_at";

fn row_to_notice(r: &Row<'_>) -> rusqlite::Result<TelegramNotice> {
    Ok(TelegramNotice {
        id: r.get("id")?,
        approver_id: r.get("approver_id")?,
        tg_chat_id: r.get("tg_chat_id")?,
        tg_message_id: r.get("tg_message_id")?,
        kind: col_enum(r, "kind")?,
        detail: col_enum(r, "detail")?,
        language: r.get("language")?,
        dirty: r.get("dirty")?,
        dirty_since: col_ts_opt(r, "dirty_since")?,
        created_at: col_ts(r, "created_at")?,
        closed_at: col_ts_opt(r, "closed_at")?,
        items: Vec::new(),
    })
}

fn load_items(c: &Connection, notice_id: &str) -> Result<Vec<NoticeItem>> {
    let mut st = c.prepare_cached(
        "SELECT action_id, position, nonce, state, confirm_until FROM telegram_notice_items
         WHERE notice_id = ?1 ORDER BY position",
    )?;
    let items = st
        .query_map([notice_id], |r| {
            Ok(NoticeItem {
                action_id: r.get("action_id")?,
                position: r.get("position")?,
                nonce: r.get("nonce")?,
                state: col_enum(r, "state")?,
                confirm_until: col_ts_opt(r, "confirm_until")?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(items)
}

fn get_notice_conn(c: &Connection, id: &str) -> Result<TelegramNotice> {
    let mut n = c
        .query_row(&format!("SELECT {NOTICE_COLS} FROM telegram_notices WHERE id = ?1"), [id], row_to_notice)
        .optional()?
        .ok_or_else(|| CoreError::not_found("telegram notice", id))?;
    n.items = load_items(c, id)?;
    Ok(n)
}

fn internal_value(c: &Connection, key: &str) -> Result<Option<Value>> {
    let raw: Option<String> =
        c.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0)).optional()?;
    Ok(raw.and_then(|r| serde_json::from_str(&r).ok()))
}

impl Store {
    // --------------------------------------------------------------------------- approvers

    /// Approvers by link date.
    pub fn list_telegram_approvers(&self) -> Result<Vec<TelegramApprover>> {
        self.with_conn(|c| {
            let mut st =
                c.prepare(&format!("SELECT {APPROVER_COLS} FROM telegram_approvers ORDER BY linked_at, id"))?;
            Ok(st.query_map([], row_to_approver)?.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    pub fn get_telegram_approver(&self, id: &str) -> Result<TelegramApprover> {
        self.with_conn(|c| {
            c.query_row(&format!("SELECT {APPROVER_COLS} FROM telegram_approvers WHERE id = ?1"), [id], row_to_approver)
                .optional()?
                .ok_or_else(|| CoreError::not_found("telegram approver", id))
        })
    }

    /// The approver with this Telegram user id **and** this private chat id (both must match).
    pub fn find_telegram_approver(&self, tg_user_id: i64, tg_chat_id: i64) -> Result<Option<TelegramApprover>> {
        self.with_conn(|c| {
            Ok(c.query_row(
                &format!("SELECT {APPROVER_COLS} FROM telegram_approvers WHERE tg_user_id = ?1 AND tg_chat_id = ?2"),
                params![tg_user_id, tg_chat_id],
                row_to_approver,
            )
            .optional()?)
        })
    }

    /// Links an approver (or refreshes name and chat of one already linked). Returns the
    /// approver and whether it is new. Fails with `Conflict` beyond [`MAX_APPROVERS`].
    pub fn link_telegram_approver(
        &self,
        tg_user_id: i64,
        tg_chat_id: i64,
        name: &str,
        username: Option<&str>,
    ) -> Result<(TelegramApprover, bool)> {
        let ts = ts_to_sql(&now());
        self.with_tx(|tx| {
            let existing: Option<String> = tx
                .query_row("SELECT id FROM telegram_approvers WHERE tg_user_id = ?1", [tg_user_id], |r| r.get(0))
                .optional()?;
            let (id, created) = match existing {
                Some(id) => {
                    tx.execute(
                        "UPDATE telegram_approvers SET tg_chat_id = ?2, name = ?3, username = ?4, last_seen_at = ?5
                         WHERE id = ?1",
                        params![id, tg_chat_id, name, username, ts],
                    )?;
                    (id, false)
                }
                None => {
                    let n: i64 = tx.query_row("SELECT COUNT(*) FROM telegram_approvers", [], |r| r.get(0))?;
                    if n as usize >= MAX_APPROVERS {
                        return Err(CoreError::Conflict(format!("at most {MAX_APPROVERS} Telegram approvers")));
                    }
                    let id = new_id();
                    tx.execute(
                        "INSERT INTO telegram_approvers(id, tg_user_id, tg_chat_id, name, username, linked_at, last_seen_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
                        params![id, tg_user_id, tg_chat_id, name, username, ts],
                    )?;
                    (id, true)
                }
            };
            let a = tx.query_row(
                &format!("SELECT {APPROVER_COLS} FROM telegram_approvers WHERE id = ?1"),
                [&id],
                row_to_approver,
            )?;
            Ok((a, created))
        })
    }

    pub fn touch_telegram_approver(&self, id: &str) -> Result<()> {
        self.with_conn(|c| {
            c.execute("UPDATE telegram_approvers SET last_seen_at = ?2 WHERE id = ?1", params![id, ts_to_sql(&now())])?;
            Ok(())
        })
    }

    /// Removes an approver and the records of the approval messages sent to them.
    pub fn delete_telegram_approver(&self, id: &str) -> Result<()> {
        self.with_conn(|c| {
            if c.execute("DELETE FROM telegram_approvers WHERE id = ?1", [id])? == 0 {
                return Err(CoreError::not_found("telegram approver", id));
            }
            Ok(())
        })
    }

    // ------------------------------------------------------------------------------- chats

    pub fn list_telegram_chats(&self) -> Result<Vec<TelegramChat>> {
        self.with_conn(list_chats_conn)
    }

    pub fn get_telegram_chat(&self, id: &str) -> Result<TelegramChat> {
        self.with_conn(|c| get_chat_conn(c, id))
    }

    pub fn find_telegram_chat(&self, tg_chat_id: i64) -> Result<Option<TelegramChat>> {
        self.with_conn(|c| find_chat_conn(c, tg_chat_id))
    }

    /// Records that a chat exists (somebody wrote to the bot, or the bot was added to it).
    /// New chats are `pending`; a known chat gets its username refreshed and, unless it is
    /// allowed, its title too. The title of an allowed chat is the one the user saw when
    /// allowing it: a later name on Telegram only goes to `live_title`, so that nobody can
    /// rename themselves into a chat the user trusts. At most
    /// [`MAX_PENDING_CHATS`] wait for a decision: the ones seen longest ago are dropped.
    pub fn observe_telegram_chat(
        &self,
        tg_chat_id: i64,
        kind: TelegramChatKind,
        title: &str,
        username: Option<&str>,
    ) -> Result<TelegramChat> {
        let ts = ts_to_sql(&now());
        self.with_tx(|tx| {
            let n = tx.execute(
                "UPDATE telegram_chats SET kind = ?2, current_title = ?3, username = ?4, last_seen_at = ?5,
                        bot_present = 1, title = CASE WHEN access = 'allowed' THEN title ELSE ?3 END
                 WHERE tg_chat_id = ?1",
                params![tg_chat_id, kind.as_str(), title, username, ts],
            )?;
            if n == 0 {
                let pending: i64 =
                    tx.query_row("SELECT COUNT(*) FROM telegram_chats WHERE access = 'pending'", [], |r| r.get(0))?;
                let excess = pending + 1 - MAX_PENDING_CHATS as i64;
                if excess > 0 {
                    let mut st = tx.prepare(
                        "SELECT id FROM telegram_chats WHERE access = 'pending' ORDER BY last_seen_at, id LIMIT ?1",
                    )?;
                    let old = st.query_map([excess], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
                    for id in old {
                        forget_chat_conn(tx, &id)?;
                    }
                }
                tx.execute(
                    "INSERT INTO telegram_chats(id, tg_chat_id, kind, title, current_title, username, access,
                                                bot_present, first_seen_at, last_seen_at)
                     VALUES (?1, ?2, ?3, ?4, ?4, ?5, 'pending', 1, ?6, ?6)",
                    params![new_id(), tg_chat_id, kind.as_str(), title, username, ts],
                )?;
            }
            find_chat_conn(tx, tg_chat_id)?.ok_or_else(|| CoreError::not_found("telegram chat", tg_chat_id.to_string()))
        })
    }

    /// The bot was removed from (or added back to) a known chat.
    pub fn set_telegram_chat_presence(&self, tg_chat_id: i64, present: bool) -> Result<()> {
        self.with_conn(|c| {
            c.execute(
                "UPDATE telegram_chats SET bot_present = ?2 WHERE tg_chat_id = ?1",
                params![tg_chat_id, present],
            )?;
            Ok(())
        })
    }

    /// A group became a supergroup: Telegram changes its id, our id (tags, rules, scopes) stays.
    pub fn migrate_telegram_chat(&self, old_tg_chat_id: i64, new_tg_chat_id: i64) -> Result<()> {
        self.with_tx(|tx| {
            // If the new id was already seen as a separate chat, the old row wins (it has the history).
            let dup: Option<String> = tx
                .query_row("SELECT id FROM telegram_chats WHERE tg_chat_id = ?1", [new_tg_chat_id], |r| r.get(0))
                .optional()?;
            let old: Option<String> = tx
                .query_row("SELECT id FROM telegram_chats WHERE tg_chat_id = ?1", [old_tg_chat_id], |r| r.get(0))
                .optional()?;
            let Some(old) = old else { return Ok(()) };
            if let Some(dup) = dup {
                forget_chat_conn(tx, &dup)?;
            }
            tx.execute(
                "UPDATE telegram_chats SET tg_chat_id = ?2, kind = 'supergroup' WHERE id = ?1",
                params![old, new_tg_chat_id],
            )?;
            Ok(())
        })
    }

    /// The user's decision about a chat. Blocking a chat also deletes its stored messages;
    /// taking back the permission (`pending`) keeps them, unreadable by the AI. Every change
    /// brings the title up to date with Telegram: allowing freezes the name the user sees at
    /// that moment.
    pub fn set_telegram_chat_access(&self, id: &str, access: TelegramChatAccess) -> Result<TelegramChat> {
        self.with_tx(|tx| {
            let current = get_chat_conn(tx, id)?;
            if current.access != access {
                let allowed_at = (access == TelegramChatAccess::Allowed).then(|| ts_to_sql(&now()));
                tx.execute(
                    "UPDATE telegram_chats SET access = ?2, allowed_at = ?3, title = COALESCE(current_title, title)
                     WHERE id = ?1",
                    params![id, access.as_str(), allowed_at],
                )?;
                if access == TelegramChatAccess::Blocked {
                    tx.execute("DELETE FROM telegram_messages WHERE chat_id = ?1", [id])?;
                    tx.execute("UPDATE telegram_chats SET last_message_at = NULL WHERE id = ?1", [id])?;
                }
            }
            get_chat_conn(tx, id)
        })
    }

    /// Forgets a chat: its messages, tags, rules and its id in the key scopes.
    pub fn delete_telegram_chat(&self, id: &str) -> Result<()> {
        self.with_tx(|tx| {
            get_chat_conn(tx, id)?;
            forget_chat_conn(tx, id)
        })
    }

    // ---------------------------------------------------------------------------- messages

    /// Stores a message once (`UNIQUE (chat_id, tg_message_id)`: a redelivered update is a
    /// no-op). Returns `None` when it was already stored.
    pub fn insert_telegram_message(&self, new: &NewTelegramMessage) -> Result<Option<TelegramMessage>> {
        let id = new_id();
        self.with_tx(|tx| {
            let n = tx
                .execute(
                    "INSERT OR IGNORE INTO telegram_messages(id, chat_id, tg_message_id, direction, sender_tg_id,
                        sender_name, sender_username, sender_is_bot, kind, text, date, reply_to_tg_message_id, action_id)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                    params![
                        id,
                        new.chat_id,
                        new.tg_message_id,
                        new.direction.as_str(),
                        new.sender_tg_id,
                        new.sender_name,
                        new.sender_username,
                        new.sender_is_bot,
                        new.kind.as_str(),
                        new.text,
                        ts_to_sql(&new.date),
                        new.reply_to_tg_message_id,
                        new.action_id
                    ],
                )
                .map_err(|e| map_constraint(e, "telegram message"))?;
            if n == 0 {
                return Ok(None);
            }
            tx.execute(
                "UPDATE telegram_chats SET last_message_at = ?2
                 WHERE id = ?1 AND (last_message_at IS NULL OR last_message_at < ?2)",
                params![new.chat_id, ts_to_sql(&new.date)],
            )?;
            Ok(Some(tx.query_row(&format!("{MESSAGE_SELECT} WHERE m.id = ?1"), [&id], row_to_message)?))
        })
    }

    pub fn get_telegram_message(&self, id: &str) -> Result<TelegramMessage> {
        self.with_conn(|c| {
            c.query_row(&format!("{MESSAGE_SELECT} WHERE m.id = ?1"), [id], row_to_message)
                .optional()?
                .ok_or_else(|| CoreError::not_found("telegram message", id))
        })
    }

    /// The latest `limit` messages of a chat (older than the message `before`, not older than
    /// `since`), returned in chronological order. `total` counts every message matching the
    /// filters, so `total > items.len()` means there are older ones.
    pub fn list_telegram_messages(
        &self,
        chat_id: &str,
        limit: Option<u32>,
        before: Option<&str>,
        since: Option<Timestamp>,
    ) -> Result<Page<TelegramMessage>> {
        let limit = clamp_limit(limit);
        self.with_conn(|c| {
            let before_key: Option<(String, String)> = match before {
                Some(id) => Some(
                    c.query_row(
                        "SELECT date, id FROM telegram_messages WHERE id = ?1 AND chat_id = ?2",
                        params![id, chat_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?
                    .ok_or_else(|| CoreError::not_found("telegram message", id))?,
                ),
                None => None,
            };
            let (b_date, b_id) = before_key.unzip();
            let since = ts_opt_sql(&since);
            let filter = "m.chat_id = ?1 AND (?2 IS NULL OR m.date < ?2 OR (m.date = ?2 AND m.id < ?3))
                          AND (?4 IS NULL OR m.date >= ?4)";
            let total: i64 = c.query_row(
                &format!("SELECT COUNT(*) FROM telegram_messages m WHERE {filter}"),
                params![chat_id, b_date, b_id, since],
                |r| r.get(0),
            )?;
            let mut st =
                c.prepare(&format!("{MESSAGE_SELECT} WHERE {filter} ORDER BY m.date DESC, m.id DESC LIMIT {limit}"))?;
            let mut items = st
                .query_map(params![chat_id, b_date, b_id, since], row_to_message)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            items.reverse();
            Ok(Page { items, total: total.max(0) as u64, limit, offset: 0 })
        })
    }

    /// Deletes every stored message of a chat; returns how many.
    pub fn clear_telegram_messages(&self, chat_id: &str) -> Result<usize> {
        self.with_tx(|tx| {
            get_chat_conn(tx, chat_id)?;
            let n = tx.execute("DELETE FROM telegram_messages WHERE chat_id = ?1", [chat_id])?;
            tx.execute("UPDATE telegram_chats SET last_message_at = NULL WHERE id = ?1", [chat_id])?;
            Ok(n)
        })
    }

    /// Retention: deletes messages older than `before` and, per chat, everything beyond the
    /// newest `keep_per_chat`. Returns how many were deleted.
    pub fn purge_telegram_messages(&self, before: Timestamp, keep_per_chat: u32) -> Result<usize> {
        self.with_tx(|tx| {
            let mut n = tx.execute("DELETE FROM telegram_messages WHERE date < ?1", [ts_to_sql(&before)])?;
            n += tx.execute(
                "DELETE FROM telegram_messages WHERE id IN (
                     SELECT id FROM (
                         SELECT id, ROW_NUMBER() OVER (PARTITION BY chat_id ORDER BY date DESC, id DESC) AS rn
                         FROM telegram_messages)
                     WHERE rn > ?1)",
                [keep_per_chat],
            )?;
            Ok(n)
        })
    }

    // ----------------------------------------------------------------------------- notices

    /// Records an approval message that was sent: `items` are `(action id, nonce)` by position.
    pub fn insert_telegram_notice(
        &self,
        approver_id: &str,
        tg_message_id: i64,
        kind: NoticeKind,
        detail: TelegramDetail,
        language: &str,
        items: &[(String, String)],
    ) -> Result<TelegramNotice> {
        let id = new_id();
        self.with_tx(|tx| {
            let chat: i64 = tx
                .query_row("SELECT tg_chat_id FROM telegram_approvers WHERE id = ?1", [approver_id], |r| r.get(0))
                .optional()?
                .ok_or_else(|| CoreError::not_found("telegram approver", approver_id))?;
            tx.execute(
                "INSERT INTO telegram_notices(id, approver_id, tg_chat_id, tg_message_id, kind, detail, language, dirty, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8)",
                params![id, approver_id, chat, tg_message_id, kind.as_str(), detail.as_str(), language, ts_to_sql(&now())],
            )?;
            for (pos, (action_id, nonce)) in items.iter().enumerate() {
                tx.execute(
                    "INSERT INTO telegram_notice_items(notice_id, action_id, position, nonce) VALUES (?1, ?2, ?3, ?4)",
                    params![id, action_id, pos as i64, nonce],
                )
                .map_err(|e| map_constraint(e, "telegram notice item"))?;
            }
            get_notice_conn(tx, &id)
        })
    }

    pub fn get_telegram_notice(&self, id: &str) -> Result<TelegramNotice> {
        self.with_conn(|c| get_notice_conn(c, id))
    }

    /// Messages not closed yet, oldest first.
    pub fn open_telegram_notices(&self) -> Result<Vec<TelegramNotice>> {
        self.with_conn(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {NOTICE_COLS} FROM telegram_notices WHERE closed_at IS NULL ORDER BY created_at, id"
            ))?;
            let mut notices = st.query_map([], row_to_notice)?.collect::<rusqlite::Result<Vec<_>>>()?;
            for n in &mut notices {
                n.items = load_items(c, &n.id)?;
            }
            Ok(notices)
        })
    }

    /// The message and item a button nonce belongs to. The caller must still check approver,
    /// chat and message id: the nonce alone never authorises anything.
    pub fn find_telegram_notice_by_nonce(&self, nonce: &str) -> Result<Option<(TelegramNotice, NoticeItem)>> {
        self.with_conn(|c| {
            let hit: Option<(String, String)> = c
                .query_row("SELECT notice_id, action_id FROM telegram_notice_items WHERE nonce = ?1", [nonce], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .optional()?;
            let Some((notice_id, action_id)) = hit else { return Ok(None) };
            let notice = get_notice_conn(c, &notice_id)?;
            let item = notice.items.iter().find(|i| i.action_id == action_id).cloned();
            Ok(item.map(|i| (notice, i)))
        })
    }

    /// Ids of the actions already shown to an approver (in any message, open or closed). A
    /// message that could not be kept (see [`Store::forget_telegram_notice`]) is not counted.
    pub fn telegram_noticed_actions(&self, approver_id: &str) -> Result<HashSet<String>> {
        self.with_conn(|c| {
            let mut st = c.prepare(
                "SELECT DISTINCT i.action_id FROM telegram_notice_items i
                 JOIN telegram_notices n ON n.id = i.notice_id WHERE n.approver_id = ?1",
            )?;
            Ok(st.query_map([approver_id], |r| r.get(0))?.collect::<rusqlite::Result<HashSet<String>>>()?)
        })
    }

    /// Changes the state of an item. `nonce` replaces the nonce (the old buttons stop working).
    /// The message is marked dirty.
    pub fn set_telegram_notice_item(
        &self,
        notice_id: &str,
        action_id: &str,
        state: NoticeItemState,
        nonce: Option<&str>,
        confirm_until: Option<Timestamp>,
    ) -> Result<()> {
        self.with_tx(|tx| {
            let n = tx
                .execute(
                    "UPDATE telegram_notice_items SET state = ?3, nonce = COALESCE(?4, nonce), confirm_until = ?5
                     WHERE notice_id = ?1 AND action_id = ?2",
                    params![notice_id, action_id, state.as_str(), nonce, ts_opt_sql(&confirm_until)],
                )
                .map_err(|e| map_constraint(e, "telegram notice item"))?;
            if n == 0 {
                return Err(CoreError::not_found("telegram notice item", action_id));
            }
            tx.execute("UPDATE telegram_notices SET dirty = 1 WHERE id = ?1", [notice_id])?;
            Ok(())
        })
    }

    /// `false` also forgets the failed edits (`dirty_since`).
    pub fn set_telegram_notice_dirty(&self, notice_id: &str, dirty: bool) -> Result<()> {
        self.with_conn(|c| {
            c.execute(
                "UPDATE telegram_notices SET dirty = ?2, dirty_since = CASE WHEN ?2 THEN dirty_since ELSE NULL END
                 WHERE id = ?1",
                params![notice_id, dirty],
            )?;
            Ok(())
        })
    }

    /// An edit of the message failed: it stays dirty. Returns when the first failure of this
    /// run of failures happened.
    pub fn telegram_notice_edit_failed(&self, notice_id: &str) -> Result<Timestamp> {
        self.with_tx(|tx| {
            tx.execute(
                "UPDATE telegram_notices SET dirty = 1, dirty_since = COALESCE(dirty_since, ?2) WHERE id = ?1",
                params![notice_id, ts_to_sql(&now())],
            )?;
            Ok(get_notice_conn(tx, notice_id)?.dirty_since.unwrap_or_else(now))
        })
    }

    /// Drops the record of a message that can no longer be kept in step (the approver blocked
    /// the bot, or its edits failed for too long). Its buttons stop working and its actions
    /// count as never shown: the ones still waiting are sent again when that becomes possible.
    pub fn forget_telegram_notice(&self, notice_id: &str) -> Result<()> {
        self.with_conn(|c| {
            c.execute("DELETE FROM telegram_notices WHERE id = ?1", [notice_id])?;
            Ok(())
        })
    }

    /// The message shows its final text: nothing more to do with it.
    pub fn close_telegram_notice(&self, notice_id: &str) -> Result<()> {
        self.with_tx(|tx| {
            tx.execute(
                "UPDATE telegram_notices SET closed_at = COALESCE(closed_at, ?2), dirty = 0, dirty_since = NULL
                 WHERE id = ?1",
                params![notice_id, ts_to_sql(&now())],
            )?;
            tx.execute(
                "UPDATE telegram_notice_items SET state = 'closed', confirm_until = NULL WHERE notice_id = ?1",
                [notice_id],
            )?;
            Ok(())
        })
    }

    /// Gives a new nonce to every item still usable and marks the messages dirty (the bot
    /// token may have been used by someone else). Returns how many nonces changed.
    pub fn regenerate_telegram_nonces(&self, mut new_nonce: impl FnMut() -> String) -> Result<usize> {
        self.with_tx(|tx| {
            let mut st = tx.prepare(
                "SELECT i.notice_id, i.action_id FROM telegram_notice_items i
                 JOIN telegram_notices n ON n.id = i.notice_id
                 WHERE n.closed_at IS NULL AND i.state != 'closed'",
            )?;
            let rows = st
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            drop(st);
            for (notice_id, action_id) in &rows {
                tx.execute(
                    "UPDATE telegram_notice_items SET nonce = ?3, state = 'open', confirm_until = NULL
                     WHERE notice_id = ?1 AND action_id = ?2",
                    params![notice_id, action_id, new_nonce()],
                )
                .map_err(|e| map_constraint(e, "telegram notice item"))?;
                tx.execute("UPDATE telegram_notices SET dirty = 1 WHERE id = ?1", [notice_id])?;
            }
            Ok(rows.len())
        })
    }

    /// Deletes the records of messages closed before `before`; returns how many.
    pub fn purge_closed_telegram_notices(&self, before: Timestamp) -> Result<usize> {
        self.with_conn(|c| {
            Ok(c.execute(
                "DELETE FROM telegram_notices WHERE closed_at IS NOT NULL AND closed_at < ?1",
                [ts_to_sql(&before)],
            )?)
        })
    }

    // ------------------------------------------------------------------------ runtime state

    /// Next `getUpdates` offset.
    pub fn telegram_offset(&self) -> Result<Option<i64>> {
        self.with_conn(|c| Ok(internal_value(c, keys::INTERNAL_TELEGRAM_OFFSET)?.and_then(|v| v.as_i64())))
    }

    pub fn set_telegram_offset(&self, offset: i64) -> Result<()> {
        self.with_conn(|c| write_pairs(c, &[(keys::INTERNAL_TELEGRAM_OFFSET, Value::from(offset))]))
    }

    /// Identity of the configured bot (set when the token is saved).
    pub fn telegram_bot(&self) -> Result<Option<TelegramBot>> {
        self.with_conn(|c| {
            Ok(internal_value(c, keys::INTERNAL_TELEGRAM_BOT)?.and_then(|v| serde_json::from_value(v).ok()))
        })
    }

    /// Stores the bot identity. A different bot starts from a clean update offset.
    pub fn set_telegram_bot(&self, bot: &TelegramBot) -> Result<()> {
        self.with_tx(|tx| {
            let old: Option<TelegramBot> =
                internal_value(tx, keys::INTERNAL_TELEGRAM_BOT)?.and_then(|v| serde_json::from_value(v).ok());
            if old.is_some_and(|o| o.id != bot.id) {
                tx.execute("DELETE FROM settings WHERE key = ?1", [keys::INTERNAL_TELEGRAM_OFFSET])?;
            }
            write_pairs(tx, &[(keys::INTERNAL_TELEGRAM_BOT, serde_json::to_value(bot)?)])
        })
    }

    /// After an import or a restore the user must review approvers and chats.
    pub fn telegram_needs_review(&self) -> Result<bool> {
        self.with_conn(|c| {
            Ok(internal_value(c, keys::INTERNAL_TELEGRAM_REVIEW)?.and_then(|v| v.as_bool()).unwrap_or(false))
        })
    }

    pub fn set_telegram_needs_review(&self, value: bool) -> Result<()> {
        self.with_conn(|c| write_pairs(c, &[(keys::INTERNAL_TELEGRAM_REVIEW, Value::Bool(value))]))
    }

    /// `(approvers, allowed chats, pending chats)` for the status header.
    pub fn telegram_counts(&self) -> Result<(u32, u32, u32)> {
        self.with_conn(|c| {
            Ok(c.query_row(
                "SELECT (SELECT COUNT(*) FROM telegram_approvers),
                        (SELECT COUNT(*) FROM telegram_chats WHERE access = 'allowed'),
                        (SELECT COUNT(*) FROM telegram_chats WHERE access = 'pending')",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
    }

    /// "Scollega bot": deletes the token and every Telegram row (see [`delete_all_telegram`]).
    pub fn delete_all_telegram(&self) -> Result<()> {
        self.with_tx(|tx| delete_all_telegram(tx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ApiKeyInput, AutoRuleInput, TAG_TELEGRAM_ID, TelegramScope};
    use crate::store::test_util::store;

    fn msg(chat: &TelegramChat, tg_id: i64, text: &str, age_days: i64) -> NewTelegramMessage {
        NewTelegramMessage {
            chat_id: chat.id.clone(),
            tg_message_id: tg_id,
            direction: TelegramDirection::In,
            sender_tg_id: Some(9),
            sender_name: Some("Anna".into()),
            sender_username: None,
            sender_is_bot: false,
            kind: TelegramMessageKind::Text,
            text: text.into(),
            date: now() - chrono::Duration::days(age_days) + chrono::Duration::milliseconds(tg_id),
            reply_to_tg_message_id: None,
            action_id: None,
        }
    }

    #[test]
    fn approvers_link_limit_and_lookup() {
        let s = store();
        let (a, created) = s.link_telegram_approver(10, 10, "Mario", Some("mario")).unwrap();
        assert!(created);
        assert_eq!(s.find_telegram_approver(10, 10).unwrap(), Some(a.clone()));
        assert_eq!(s.find_telegram_approver(10, 11).unwrap(), None, "both ids must match");
        assert_eq!(s.find_telegram_approver(11, 10).unwrap(), None);
        // linking again refreshes, does not duplicate
        let (again, created) = s.link_telegram_approver(10, 10, "Mario R.", None).unwrap();
        assert!(!created);
        assert_eq!((again.id.as_str(), again.name.as_str()), (a.id.as_str(), "Mario R."));
        for i in 1..MAX_APPROVERS as i64 {
            s.link_telegram_approver(10 + i, 10 + i, "X", None).unwrap();
        }
        assert!(matches!(s.link_telegram_approver(99, 99, "Y", None), Err(CoreError::Conflict(_))));
        assert_eq!(s.list_telegram_approvers().unwrap().len(), MAX_APPROVERS);
        s.delete_telegram_approver(&a.id).unwrap();
        assert!(s.delete_telegram_approver(&a.id).is_err());
        assert_eq!(s.telegram_counts().unwrap().0, MAX_APPROVERS as u32 - 1);
    }

    #[test]
    fn chats_access_messages_and_forget() {
        let s = store();
        let chat = s.observe_telegram_chat(-100, TelegramChatKind::Group, "Famiglia", None).unwrap();
        assert_eq!((chat.access, chat.bot_present, chat.message_count), (TelegramChatAccess::Pending, true, 0));
        // observed again: same row, new title
        let again = s.observe_telegram_chat(-100, TelegramChatKind::Group, "Famiglia!", None).unwrap();
        assert_eq!((again.id.as_str(), again.title.as_str()), (chat.id.as_str(), "Famiglia!"));
        let chat = s.set_telegram_chat_access(&chat.id, TelegramChatAccess::Allowed).unwrap();
        assert_eq!(s.telegram_counts().unwrap(), (0, 1, 0));

        let m1 = s.insert_telegram_message(&msg(&chat, 1, "ciao", 0)).unwrap().unwrap();
        assert!(s.insert_telegram_message(&msg(&chat, 1, "ciao", 0)).unwrap().is_none(), "redelivery is a no-op");
        let mut reply = msg(&chat, 2, "risposta", 0);
        reply.reply_to_tg_message_id = Some(1);
        let m2 = s.insert_telegram_message(&reply).unwrap().unwrap();
        assert_eq!(m2.reply_to_id.as_deref(), Some(m1.id.as_str()));
        s.insert_telegram_message(&msg(&chat, 3, "terzo", 0)).unwrap().unwrap();

        let page = s.list_telegram_messages(&chat.id, Some(2), None, None).unwrap();
        assert_eq!(page.total, 3);
        assert_eq!(page.items.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["risposta", "terzo"]);
        let older = s.list_telegram_messages(&chat.id, Some(2), Some(&page.items[0].id), None).unwrap();
        assert_eq!(older.items.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["ciao"]);
        assert!(s.list_telegram_messages(&chat.id, None, Some("nope"), None).is_err());
        let got = s.get_telegram_chat(&chat.id).unwrap();
        assert_eq!(got.message_count, 3);
        assert!(got.last_message_at.is_some());

        // tags, rule and key scope follow the chat
        s.set_tags_for_target(TagTargetKind::TelegramChat, &chat.id, &[TAG_TELEGRAM_ID.into()]).unwrap();
        assert_eq!(s.get_telegram_chat(&chat.id).unwrap().tag_ids, vec![TAG_TELEGRAM_ID]);
        let usage = s.list_tags_with_usage().unwrap().into_iter().find(|t| t.tag.id == TAG_TELEGRAM_ID).unwrap().usage;
        assert_eq!((usage.telegram_chats, usage.total), (1, 1));
        s.create_auto_rule(&AutoRuleInput {
            tool: "telegram_send_message".into(),
            api_key_id: None,
            resource_kind: Some(ResourceKind::TelegramChat),
            resource_id: Some(chat.id.clone()),
            note: None,
            enabled: true,
        })
        .unwrap();
        let scopes = ApiKeyScopes {
            telegram: TelegramScope {
                chats: Selector::Only(vec![chat.id.clone(), "other".into()]),
                read: true,
                send: false,
            },
            ..ApiKeyScopes::default()
        };
        let key =
            s.create_api_key(&ApiKeyInput { name: "K".into(), scopes, note: None, expires_at: None }).unwrap().key;

        // presence and migration keep the internal id
        s.set_telegram_chat_presence(-100, false).unwrap();
        assert!(!s.get_telegram_chat(&chat.id).unwrap().bot_present);
        s.migrate_telegram_chat(-100, -100123).unwrap();
        let moved = s.find_telegram_chat(-100123).unwrap().unwrap();
        assert_eq!((moved.id.as_str(), moved.kind), (chat.id.as_str(), TelegramChatKind::Supergroup));
        assert_eq!(moved.message_count, 3);

        // revoking keeps the messages, blocking deletes them
        s.set_telegram_chat_access(&chat.id, TelegramChatAccess::Pending).unwrap();
        assert_eq!(s.get_telegram_chat(&chat.id).unwrap().message_count, 3);
        s.set_telegram_chat_access(&chat.id, TelegramChatAccess::Blocked).unwrap();
        assert_eq!(s.get_telegram_chat(&chat.id).unwrap().message_count, 0);

        s.delete_telegram_chat(&chat.id).unwrap();
        assert!(s.get_telegram_chat(&chat.id).is_err());
        assert!(s.list_auto_rules().unwrap().is_empty());
        assert!(s.tags_for_target(TagTargetKind::TelegramChat, &chat.id).unwrap().is_empty());
        assert_eq!(s.get_api_key(&key.id).unwrap().scopes.telegram.chats, Selector::Only(vec!["other".into()]));
    }

    #[test]
    fn pending_chats_are_capped() {
        let s = store();
        let keep = s.observe_telegram_chat(1, TelegramChatKind::Private, "Tenuta", None).unwrap();
        s.set_telegram_chat_access(&keep.id, TelegramChatAccess::Allowed).unwrap();
        for i in 0..(MAX_PENDING_CHATS as i64 + 5) {
            s.observe_telegram_chat(1000 + i, TelegramChatKind::Private, &format!("c{i}"), None).unwrap();
        }
        let (_, allowed, pending) = s.telegram_counts().unwrap();
        assert_eq!((allowed, pending as usize), (1, MAX_PENDING_CHATS));
        assert!(s.find_telegram_chat(1000 + MAX_PENDING_CHATS as i64 + 4).unwrap().is_some(), "the newest stays");
    }

    #[test]
    fn retention() {
        let s = store();
        let chat = s.observe_telegram_chat(5, TelegramChatKind::Private, "Anna", None).unwrap();
        s.insert_telegram_message(&msg(&chat, 1, "vecchio", 40)).unwrap();
        for i in 2..8 {
            s.insert_telegram_message(&msg(&chat, i, "nuovo", 0)).unwrap();
        }
        assert_eq!(s.purge_telegram_messages(now() - chrono::Duration::days(30), 1000).unwrap(), 1);
        assert_eq!(s.purge_telegram_messages(now() - chrono::Duration::days(30), 4).unwrap(), 2);
        let left = s.list_telegram_messages(&chat.id, None, None, None).unwrap();
        assert_eq!(left.items.iter().map(|m| m.tg_message_id).collect::<Vec<_>>(), [4, 5, 6, 7]);
        assert_eq!(s.clear_telegram_messages(&chat.id).unwrap(), 4);
        assert_eq!(s.get_telegram_chat(&chat.id).unwrap().last_message_at, None);
    }

    #[test]
    fn notices_nonces_and_states() {
        let s = store();
        let (a, _) = s.link_telegram_approver(10, 10, "Mario", None).unwrap();
        let (b, _) = s.link_telegram_approver(20, 20, "Lucia", None).unwrap();
        let n = s
            .insert_telegram_notice(
                &a.id,
                500,
                NoticeKind::List,
                TelegramDetail::Summary,
                "it",
                &[("act1".into(), "n1".into()), ("act2".into(), "n2".into())],
            )
            .unwrap();
        assert_eq!((n.tg_chat_id, n.items.len(), n.dirty), (10, 2, false));
        // nonces are unique across messages
        assert!(matches!(
            s.insert_telegram_notice(
                &b.id,
                501,
                NoticeKind::Single,
                TelegramDetail::Summary,
                "it",
                &[("act1".into(), "n1".into())]
            ),
            Err(CoreError::Conflict(_))
        ));
        assert!(s.open_telegram_notices().unwrap().len() == 1, "the failed insert left nothing behind");

        let (found, item) = s.find_telegram_notice_by_nonce("n2").unwrap().unwrap();
        assert_eq!(
            (found.id.as_str(), item.action_id.as_str(), item.state),
            (n.id.as_str(), "act2", NoticeItemState::Open)
        );
        assert!(s.find_telegram_notice_by_nonce("nope").unwrap().is_none());
        assert_eq!(s.telegram_noticed_actions(&a.id).unwrap().len(), 2);
        assert!(s.telegram_noticed_actions(&b.id).unwrap().is_empty());

        let until = now() + chrono::Duration::seconds(60);
        s.set_telegram_notice_item(&n.id, "act2", NoticeItemState::Confirming, Some("n2b"), Some(until)).unwrap();
        assert!(s.find_telegram_notice_by_nonce("n2").unwrap().is_none(), "the old nonce is gone");
        let (found, item) = s.find_telegram_notice_by_nonce("n2b").unwrap().unwrap();
        assert!(found.dirty);
        assert_eq!((item.state, item.confirm_until.is_some()), (NoticeItemState::Confirming, true));

        let mut i = 0;
        assert_eq!(
            s.regenerate_telegram_nonces(|| {
                i += 1;
                format!("r{i}")
            })
            .unwrap(),
            2
        );
        let n2 = s.get_telegram_notice(&n.id).unwrap();
        assert!(n2.items.iter().all(|i| i.nonce.starts_with('r') && i.state == NoticeItemState::Open));

        s.close_telegram_notice(&n.id).unwrap();
        assert!(s.open_telegram_notices().unwrap().is_empty());
        assert_eq!(s.regenerate_telegram_nonces(|| "z".into()).unwrap(), 0, "closed messages are left alone");
        assert_eq!(s.purge_closed_telegram_notices(now() - chrono::Duration::days(7)).unwrap(), 0);
        assert_eq!(s.purge_closed_telegram_notices(now() + chrono::Duration::seconds(1)).unwrap(), 1);

        // removing an approver removes their messages
        s.insert_telegram_notice(
            &b.id,
            600,
            NoticeKind::Single,
            TelegramDetail::Minimal,
            "en",
            &[("a".into(), "q".into())],
        )
        .unwrap();
        s.delete_telegram_approver(&b.id).unwrap();
        assert!(s.open_telegram_notices().unwrap().is_empty());
        assert!(s.find_telegram_notice_by_nonce("q").unwrap().is_none());
    }

    #[test]
    fn runtime_state_and_disconnect() {
        let s = store();
        assert_eq!(s.telegram_offset().unwrap(), None);
        s.set_telegram_offset(42).unwrap();
        let bot =
            TelegramBot { id: 1, username: "flusso_bot".into(), name: "Flusso".into(), can_read_group_messages: None };
        s.set_telegram_bot(&bot).unwrap();
        assert_eq!(s.telegram_offset().unwrap(), Some(42), "same bot keeps the offset");
        s.set_telegram_bot(&TelegramBot { id: 2, ..bot.clone() }).unwrap();
        assert_eq!(s.telegram_offset().unwrap(), None, "another bot starts clean");
        s.set_telegram_offset(7).unwrap();
        s.set_telegram_needs_review(true).unwrap();
        assert!(s.telegram_needs_review().unwrap());

        s.put_secret_raw(TELEGRAM_SECRET_REF, b"n", b"c").unwrap();
        s.put_secret_raw("mail:1", b"n", b"c").unwrap();
        let (a, _) = s.link_telegram_approver(10, 10, "Mario", None).unwrap();
        let chat = s.observe_telegram_chat(10, TelegramChatKind::Private, "Mario", None).unwrap();
        assert!(chat.is_approver);
        s.set_tags_for_target(TagTargetKind::TelegramChat, &chat.id, &[TAG_TELEGRAM_ID.into()]).unwrap();
        s.insert_telegram_message(&msg(&chat, 1, "x", 0)).unwrap();
        s.insert_telegram_notice(
            &a.id,
            1,
            NoticeKind::Single,
            TelegramDetail::Summary,
            "it",
            &[("a".into(), "n".into())],
        )
        .unwrap();

        s.delete_all_telegram().unwrap();
        assert_eq!(s.telegram_counts().unwrap(), (0, 0, 0));
        assert_eq!(s.telegram_bot().unwrap(), None);
        assert_eq!(s.telegram_offset().unwrap(), None);
        assert!(!s.telegram_needs_review().unwrap());
        assert_eq!(s.list_secret_refs().unwrap(), vec!["mail:1"]);
        assert!(s.tags_for_target(TagTargetKind::TelegramChat, &chat.id).unwrap().is_empty());
        let n: i64 = s
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT (SELECT COUNT(*) FROM telegram_messages) + (SELECT COUNT(*) FROM telegram_notice_items)",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(n, 0);
        // the internal keys never leak into the typed settings
        assert_eq!(s.get_settings().unwrap(), crate::models::Settings::default());
    }

    #[test]
    fn an_allowed_chat_keeps_the_name_the_user_allowed() {
        let s = store();
        // pending: the title follows Telegram
        let eve = s.observe_telegram_chat(701, TelegramChatKind::Private, "Eve", Some("eve")).unwrap();
        let eve = s.observe_telegram_chat(701, TelegramChatKind::Private, "Eva", Some("eve")).unwrap().id == eve.id;
        assert!(eve);
        let chat = s.find_telegram_chat(701).unwrap().unwrap();
        assert_eq!((chat.title.as_str(), chat.live_title.as_deref()), ("Eva", None));
        // allowed: the name is frozen; whoever is on the other side cannot rename the chat
        let chat = s.set_telegram_chat_access(&chat.id, TelegramChatAccess::Allowed).unwrap();
        let chat2 = s.observe_telegram_chat(701, TelegramChatKind::Private, "Mamma", Some("eve2")).unwrap();
        assert_eq!(chat2.id, chat.id);
        assert_eq!((chat2.title.as_str(), chat2.live_title.as_deref()), ("Eva", Some("Mamma")));
        assert_eq!(chat2.username.as_deref(), Some("eve2"), "the @username is always the current one");
        assert_eq!(s.list_telegram_chats().unwrap()[0].live_title.as_deref(), Some("Mamma"));
        // back to the same name: nothing to flag
        assert_eq!(s.observe_telegram_chat(701, TelegramChatKind::Private, "Eva", None).unwrap().live_title, None);
        // taking the permission back and giving it again accepts the new name
        s.observe_telegram_chat(701, TelegramChatKind::Private, "Mamma", None).unwrap();
        let pending = s.set_telegram_chat_access(&chat.id, TelegramChatAccess::Pending).unwrap();
        assert_eq!((pending.title.as_str(), pending.live_title.as_deref()), ("Mamma", None));
        let again = s.set_telegram_chat_access(&chat.id, TelegramChatAccess::Allowed).unwrap();
        assert_eq!((again.title.as_str(), again.live_title.as_deref()), ("Mamma", None));
    }

    #[test]
    fn failed_edits_are_timed_from_the_first_failure_and_forgotten_notices_do_not_count() {
        let s = store();
        let (a, _) = s.link_telegram_approver(10, 10, "Mario", None).unwrap();
        let n = s
            .insert_telegram_notice(
                &a.id,
                1,
                NoticeKind::Single,
                TelegramDetail::Summary,
                "it",
                &[("act".into(), "nonce-1".into())],
            )
            .unwrap();
        assert_eq!(n.dirty_since, None);
        let first = s.telegram_notice_edit_failed(&n.id).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert_eq!(s.telegram_notice_edit_failed(&n.id).unwrap(), first, "the first failure is kept");
        let got = s.get_telegram_notice(&n.id).unwrap();
        assert!(got.dirty && got.dirty_since == Some(first));
        s.set_telegram_notice_dirty(&n.id, true).unwrap();
        assert_eq!(s.get_telegram_notice(&n.id).unwrap().dirty_since, Some(first));
        s.set_telegram_notice_dirty(&n.id, false).unwrap();
        assert_eq!(s.get_telegram_notice(&n.id).unwrap().dirty_since, None, "a successful edit starts over");

        assert!(s.telegram_noticed_actions(&a.id).unwrap().contains("act"));
        s.forget_telegram_notice(&n.id).unwrap();
        assert!(s.telegram_noticed_actions(&a.id).unwrap().is_empty(), "the action can be sent again");
        assert!(s.find_telegram_notice_by_nonce("nonce-1").unwrap().is_none(), "the old buttons are dead");
    }
}
