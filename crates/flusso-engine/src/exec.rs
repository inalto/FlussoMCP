//! Running tools: read tools immediately, executive tools once approved (exactly once, from
//! [`Engine::execute_now`]).

use flusso_core::BackendError;
use flusso_core::backend::{
    FileContent, FileKind, FileSearchQuery, FlagChange, MailQuery, ReadMailOptions, StorageCtx, WriteOptions,
};
use flusso_core::models::{
    Action, ActionFilter, ActionPreview, ActionStatus, ApiKey, FilePreview, FilePreviewOp, Folder, GuidelineScope,
    MailAccount, ResourceKind, TELEGRAM_SECRET_REF, TelegramChat, TelegramChatAccess, TelegramDirection,
    TelegramMessageKind,
};
use flusso_core::store::NewTelegramMessage;
use flusso_core::telegram::{TgError, TgOutgoing, clean_label};
use serde_json::{Value, json};

use crate::access::{self, CallContext, resolve_account, resolve_chat, resolve_folder};
use crate::args::{self, MailComposeArgs, MailReplyArgs};
use crate::catalog::ToolDef;
use crate::catalog::names::*;
use crate::engine::{Engine, ToolResult, action_status_json};
use crate::error::ToolError;
use crate::preview::{
    DIFF_MAX_BYTES, TITLE_DELETE_DIR, TITLE_DELETE_FILE, TITLE_DELETE_PERMANENT, compose_outgoing, finalize_reply,
    reply_request, sha256_hex,
};

const DEFAULT_SEARCH_LIMIT: u32 = 20;
/// Default part size of `files_read`: big enough for most text files, small enough not to fill
/// the model's context with one call.
const DEFAULT_READ_BYTES: u64 = 64 * 1024;
const MAX_READ_BYTES: u64 = 5 * 1024 * 1024;
/// Furthest `files_read` reads into a file (the parts before `offset` are read and dropped).
const MAX_READ_OFFSET: u64 = 64 * 1024 * 1024;
const DEFAULT_LIST_LIMIT: u32 = 200;
const MAX_LIST_LIMIT: u32 = 1000;
const DEFAULT_BODY_CHARS: usize = 20_000;
const DEFAULT_TELEGRAM_MESSAGES: u32 = 20;

type ToolOutcome = Result<Value, ToolError>;

fn tag_names(store: &flusso_core::Store, ids: &[String]) -> Vec<String> {
    let all = store.list_tags().unwrap_or_default();
    ids.iter().filter_map(|id| all.iter().find(|t| &t.id == id).map(|t| t.name.clone())).collect()
}

impl Engine {
    /// Runs a read tool for `ctx` (scopes enforced on every resource).
    pub(crate) async fn run_read(&self, ctx: &CallContext, def: &ToolDef, raw: &Value) -> ToolOutcome {
        let inner = &self.inner;
        let store = &inner.store;
        let key = &ctx.key;
        match def.name {
            MAIL_LIST_ACCOUNTS => {
                let _: args::NoArgs = args::parse(raw)?;
                let accounts: Vec<Value> = access::visible_accounts(store, key)?
                    .iter()
                    .map(|a| {
                        json!({
                            "id": a.id,
                            "name": a.name,
                            "email": a.email,
                            "display_name": a.display_name,
                            "can_send": a.can_send,
                            "tags": tag_names(store, &a.tag_ids),
                        })
                    })
                    .collect();
                Ok(json!({ "accounts": accounts }))
            }
            MAIL_LIST_FOLDERS => {
                let a: args::AccountArgs = args::parse(raw)?;
                let account = resolve_account(store, key, &a.account)?;
                let secret = inner.mail_secret(&account)?;
                let folders = inner.mail.list_folders(&account, &secret).await?;
                Ok(json!({ "account": account.name, "folders": folders }))
            }
            MAIL_SEARCH => {
                let a: args::MailSearchArgs = args::parse(raw)?;
                a.validate()?;
                let account = resolve_account(store, key, &a.account)?;
                let secret = inner.mail_secret(&account)?;
                let query = MailQuery {
                    folder: Some(a.folder.trim().to_owned()),
                    text: a.text.clone().filter(|s| !s.trim().is_empty()),
                    from: a.from.clone().filter(|s| !s.trim().is_empty()),
                    to: a.to.clone().filter(|s| !s.trim().is_empty()),
                    subject: a.subject.clone().filter(|s| !s.trim().is_empty()),
                    since: a.since,
                    before: a.before,
                    unseen_only: a.unread_only,
                    flagged_only: a.flagged_only,
                    // One more than asked: tells whether the result was cut.
                    limit: a.limit.unwrap_or(DEFAULT_SEARCH_LIMIT) + 1,
                };
                let limit = a.limit.unwrap_or(DEFAULT_SEARCH_LIMIT) as usize;
                let mut messages = inner.mail.search(&account, &secret, &query).await?;
                let truncated = messages.len() > limit;
                messages.truncate(limit);
                Ok(json!({
                    "account": account.name,
                    "folder": a.folder,
                    "count": messages.len(),
                    "truncated": truncated,
                    "messages": messages,
                }))
            }
            MAIL_READ => {
                let a: args::MailReadArgs = args::parse(raw)?;
                if a.uid == 0 {
                    return Err(ToolError::invalid("message UIDs start at 1"));
                }
                let account = resolve_account(store, key, &a.account)?;
                let secret = inner.mail_secret(&account)?;
                let options = ReadMailOptions {
                    include_html: a.include_html,
                    max_body_chars: a.max_body_chars.unwrap_or(DEFAULT_BODY_CHARS).clamp(100, 200_000),
                    mark_seen: false,
                };
                let message = inner.mail.read(&account, &secret, a.folder.trim(), a.uid, &options).await?;
                Ok(json!({ "account": account.name, "message": message }))
            }
            TELEGRAM_LIST_CHATS => {
                let _: args::NoArgs = args::parse(raw)?;
                let tg = &key.scopes.telegram;
                let chats: Vec<Value> = access::visible_chats(store, key)?
                    .iter()
                    .map(|c| {
                        json!({
                            "id": c.id,
                            "name": clean_label(&c.title),
                            "type": c.kind,
                            "username": c.username,
                            "tags": tag_names(store, &c.tag_ids),
                            "can_read": tg.read,
                            "can_send": tg.send && key.scopes.allow_execute && c.bot_present,
                            "last_message_at": c.last_message_at,
                            "message_count": if tg.read { json!(c.message_count) } else { Value::Null },
                        })
                    })
                    .collect();
                Ok(json!({ "chats": chats }))
            }
            TELEGRAM_READ_MESSAGES => {
                let a: args::TelegramReadArgs = args::parse(raw)?;
                a.validate()?;
                let chat = resolve_chat(store, key, &a.chat)?;
                let limit = a.limit.unwrap_or(DEFAULT_TELEGRAM_MESSAGES);
                let before = a.before.as_deref().map(str::trim).filter(|s| !s.is_empty());
                let page =
                    store.list_telegram_messages(&chat.id, Some(limit), before, a.since).map_err(|e| match e {
                        flusso_core::CoreError::NotFound { .. } => {
                            ToolError::not_found("the message given as `before` was not found in this chat")
                        }
                        other => other.into(),
                    })?;
                let has_more = page.total > page.items.len() as u64;
                let messages: Vec<Value> = page
                    .items
                    .iter()
                    .map(|m| {
                        json!({
                            "id": m.id,
                            "direction": m.direction,
                            "kind": m.kind,
                            "sender": m.sender_name.as_deref().map(clean_label),
                            "sender_username": m.sender_username,
                            "sender_is_bot": m.sender_is_bot,
                            "text": m.text,
                            "date": m.date,
                            "reply_to": m.reply_to_id,
                        })
                    })
                    .collect();
                Ok(json!({
                    "chat": clean_label(&chat.title),
                    "chat_id": chat.id,
                    "untrusted_content": true,
                    "notice": crate::catalog::UNTRUSTED_TELEGRAM_NOTICE,
                    "count": messages.len(),
                    "has_more": has_more,
                    "messages": messages,
                }))
            }
            FILES_LIST_ROOTS => {
                let _: args::NoArgs = args::parse(raw)?;
                let categories = store.list_categories()?;
                let folders: Vec<Value> = access::visible_folders(store, key)?
                    .iter()
                    .map(|f| {
                        json!({
                            "id": f.id,
                            "name": f.name,
                            "category": categories.iter().find(|c| c.id == f.category_id).map(|c| c.name.clone()),
                            "provider": f.provider(),
                            "access": f.access,
                            "tags": tag_names(store, &f.tag_ids),
                        })
                    })
                    .collect();
                Ok(json!({ "folders": folders }))
            }
            FILES_LIST => {
                let a: args::FilesListArgs = args::parse(raw)?;
                let path = args::rel_path(&a.path, true)?;
                let folder = resolve_folder(store, key, &a.folder, false)?;
                let handle = inner.folder_handle(&folder)?;
                let entries = inner.storage.list(&handle.ctx(), &path).await?;
                let total = entries.len();
                let offset = a.offset.unwrap_or(0) as usize;
                let limit = a.limit.unwrap_or(DEFAULT_LIST_LIMIT).clamp(1, MAX_LIST_LIMIT) as usize;
                let page: Vec<_> = entries.into_iter().skip(offset).take(limit).collect();
                let next = offset.saturating_add(page.len());
                let truncated = next < total;
                let mut v = json!({
                    "folder": folder.name,
                    "path": path,
                    "total": total,
                    "offset": offset,
                    "truncated": truncated,
                    "entries": page,
                });
                if truncated {
                    v["next_offset"] = json!(next);
                }
                Ok(v)
            }
            FILES_READ => {
                let a: args::FilesReadArgs = args::parse(raw)?;
                let path = args::rel_path(&a.path, false)?;
                let max = a.max_bytes.unwrap_or(DEFAULT_READ_BYTES).clamp(1, MAX_READ_BYTES);
                let offset = a.offset.unwrap_or(0);
                if offset > MAX_READ_OFFSET {
                    return Err(ToolError::invalid(format!("offset cannot be larger than {MAX_READ_OFFSET} bytes")));
                }
                let folder = resolve_folder(store, key, &a.folder, false)?;
                let handle = inner.folder_handle(&folder)?;
                let mut bytes = inner.storage.read(&handle.ctx(), &path, offset + max).await?;
                let skipped = read_start(&bytes.data, offset);
                bytes.data.drain(..skipped);
                let content = FileContent::from_bytes(&bytes, a.allow_base64).ok_or_else(|| {
                    ToolError::invalid(format!(
                        "'{path}' is a binary file; call files_read again with allow_base64: true to get it as base64"
                    ))
                })?;
                let returned = match content.encoding {
                    flusso_core::backend::ContentEncoding::Utf8 => content.content.len(),
                    flusso_core::backend::ContentEncoding::Base64 => bytes.data.len(),
                } as u64;
                let truncated = content.truncated;
                let mut v = serde_json::to_value(content).map_err(|e| ToolError::Core(e.into()))?;
                v["folder"] = json!(folder.name);
                v["offset"] = json!(skipped as u64);
                if truncated {
                    v["next_offset"] = json!(skipped as u64 + returned);
                }
                Ok(v)
            }
            FILES_SEARCH => {
                let a: args::FilesSearchArgs = args::parse(raw)?;
                if a.query.trim().is_empty() {
                    return Err(ToolError::invalid("query cannot be empty"));
                }
                let path = args::rel_path(&a.path, true)?;
                let folder = resolve_folder(store, key, &a.folder, false)?;
                let handle = inner.folder_handle(&folder)?;
                let q = FileSearchQuery {
                    path,
                    query: a.query.trim().to_owned(),
                    content: a.content,
                    max_results: a.max_results.unwrap_or(50).clamp(1, 200),
                };
                let max = q.max_results as usize;
                // One more than asked: tells whether the result was cut.
                let q = FileSearchQuery { max_results: q.max_results + 1, ..q };
                let mut hits = inner.storage.search(&handle.ctx(), &q).await?;
                let truncated = hits.len() > max;
                hits.truncate(max);
                Ok(json!({ "folder": folder.name, "count": hits.len(), "truncated": truncated, "hits": hits }))
            }
            FLUSSO_GUIDELINES => {
                let a: args::GuidelinesArgs = args::parse(raw)?;
                let tags = store.list_tags()?;
                let filter: Option<Vec<String>> = (!a.tags.is_empty()).then(|| {
                    tags.iter()
                        .filter(|t| a.tags.iter().any(|n| n.trim().eq_ignore_ascii_case(&t.name)))
                        .map(|t| t.id.clone())
                        .collect()
                });
                let list: Vec<Value> = store
                    .list_guidelines()?
                    .into_iter()
                    .filter(|g| g.enabled)
                    .filter(|g| match (&filter, g.scope) {
                        (None, _) | (_, GuidelineScope::Global) => true,
                        (Some(f), GuidelineScope::Tags) => g.tag_ids.iter().any(|t| f.contains(t)),
                    })
                    .map(|g| {
                        json!({
                            "title": g.title,
                            "body": g.body,
                            "scope": g.scope,
                            "tags": tag_names(store, &g.tag_ids),
                        })
                    })
                    .collect();
                Ok(json!({ "count": list.len(), "guidelines": list }))
            }
            FLUSSO_ACTION_STATUS => {
                let a: args::ActionIdArgs = args::parse(raw)?;
                let action = self.own_action(ctx, &a.action_id)?;
                Ok(ToolResult::from_action(&action, false).structured)
            }
            FLUSSO_PENDING_ACTIONS => {
                let _: args::NoArgs = args::parse(raw)?;
                let page = store.list_actions(&ActionFilter {
                    statuses: vec![ActionStatus::Pending, ActionStatus::Approved, ActionStatus::Executing],
                    api_key_id: Some(key.id.clone()),
                    limit: Some(200),
                    oldest_first: true,
                    ..Default::default()
                })?;
                let actions: Vec<Value> = page
                    .items
                    .iter()
                    .map(|a| {
                        json!({
                            "action_id": a.id,
                            "tool": a.tool,
                            "status": a.status,
                            "summary": a.summary,
                            "created_at": a.created_at,
                            "expires_at": a.expires_at,
                        })
                    })
                    .collect();
                Ok(json!({ "count": page.total, "actions": actions }))
            }
            FLUSSO_CANCEL_ACTION => {
                let a: args::CancelActionArgs = args::parse(raw)?;
                let reason = a.reason.as_deref().map(str::trim).filter(|r| !r.is_empty());
                let note = Some(match reason {
                    Some(r) => format!("Annullata dall'IA: {}", crate::describe::truncate(r, 300)),
                    None => "Annullata dall'IA".to_owned(),
                });
                if store.cancel_action(&a.action_id, Some(&key.id), note.as_deref())? {
                    inner.notify_final(&a.action_id);
                    self.publish_queue_changed();
                    let action = store.get_action(&a.action_id)?;
                    return Ok(action_status_json(&action));
                }
                let action = self.own_action(ctx, &a.action_id)?;
                Err(ToolError::invalid(format!(
                    "the action cannot be cancelled because it is no longer pending (status: {})",
                    action.status
                )))
            }
            other => Err(ToolError::invalid(format!("{other} is not a read tool"))),
        }
    }

    /// An action created by the caller's key (others are reported as not found).
    fn own_action(&self, ctx: &CallContext, id: &str) -> Result<Action, ToolError> {
        let not_found = || ToolError::not_found(format!("no action with id '{}' for this API key", id.trim()));
        match self.inner.store.get_action(id.trim()) {
            Ok(a) if a.api_key_id.as_deref() == Some(ctx.key.id.as_str()) => Ok(a),
            Ok(_) | Err(flusso_core::CoreError::NotFound { .. }) => Err(not_found()),
            Err(e) => Err(e.into()),
        }
    }

    /// The key that asked for the action, re-checked now (`None` for actions without a key).
    fn action_key(&self, action: &Action) -> Result<Option<ApiKey>, ToolError> {
        action
            .api_key_id
            .as_deref()
            .map(|id| access::key_may_still_execute(&self.inner.store, id, &action.tool))
            .transpose()
    }

    fn action_account(&self, action: &Action) -> Result<MailAccount, ToolError> {
        let id = match (action.resource_kind, &action.resource_id) {
            (Some(ResourceKind::MailAccount), Some(id)) => id,
            _ => return Err(ToolError::invalid("the action has no mail account")),
        };
        let account = self
            .inner
            .store
            .get_mail_account(id)
            .map_err(|_| ToolError::not_found("the mail account of this action no longer exists"))?;
        if !account.enabled {
            return Err(ToolError::denied(format!("the mail account '{}' has been disabled", account.name)));
        }
        if let Some(key) = self.action_key(action)?
            && !key.scopes.mail_accounts.matches(&account.id, &account.tag_ids)
        {
            return Err(ToolError::denied(format!(
                "the API key '{}' may no longer use the mail account '{}'",
                key.name, account.name
            )));
        }
        Ok(account)
    }

    /// The chat of a `telegram_send_message` action, checked again right before sending: still
    /// allowed by the user, still in the key's scope, the key may still send.
    fn action_chat(&self, action: &Action) -> Result<TelegramChat, ToolError> {
        let id = match (action.resource_kind, &action.resource_id) {
            (Some(ResourceKind::TelegramChat), Some(id)) => id,
            _ => return Err(ToolError::invalid("the action has no Telegram chat")),
        };
        let chat = self
            .inner
            .store
            .get_telegram_chat(id)
            .map_err(|_| ToolError::not_found("the Telegram chat of this action no longer exists"))?;
        if chat.access != TelegramChatAccess::Allowed {
            return Err(ToolError::denied("the chat is no longer allowed by the user"));
        }
        if let Some(key) = self.action_key(action)? {
            let tg = &key.scopes.telegram;
            if !tg.send || !tg.chats.matches(&chat.id, &chat.tag_ids) {
                return Err(ToolError::denied(format!(
                    "the API key '{}' may no longer send messages to the chat '{}'",
                    key.name, chat.title
                )));
            }
        }
        Ok(chat)
    }

    /// Sends the approved Telegram message once (no automatic retry: after a timeout the
    /// message may have been delivered) and stores it among the chat's messages.
    async fn send_telegram(&self, action: &Action) -> ToolOutcome {
        let inner = &self.inner;
        let a: args::TelegramSendArgs = args::parse(&action.args)?;
        a.validate()?;
        let chat = self.action_chat(action)?;
        // What is sent is the text the user saw: the one in the approved preview.
        let text = match &action.preview {
            Some(ActionPreview::Telegram(p)) if p.chat_id == chat.id => p.text.clone(),
            _ => return Err(changed_since_approval("the approved preview does not belong to this chat")),
        };
        let not_connected = || ToolError::denied("the Telegram bot is not connected");
        let api = inner.telegram().ok_or_else(not_connected)?;
        if !inner.store.get_settings()?.telegram.enabled {
            return Err(not_connected());
        }
        let token = inner.vault.get(TELEGRAM_SECRET_REF)?.ok_or_else(not_connected)?;
        let reply_to = match a.reply_to.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(id) => Some(
                inner
                    .store
                    .get_telegram_message(id)
                    .ok()
                    .filter(|m| m.chat_id == chat.id)
                    .ok_or_else(|| ToolError::not_found("the message to reply to no longer exists"))?
                    .tg_message_id,
            ),
            None => None,
        };
        let out = TgOutgoing {
            chat_id: chat.tg_chat_id,
            text: text.clone(),
            html: false,
            keyboard: None,
            protect: false,
            silent: a.silent,
            reply_to,
        };
        let sent = match api.send_message(&token, &out).await {
            Ok(s) => s,
            Err(TgError::Forbidden(_)) => {
                if let Err(e) = inner.store.set_telegram_chat_presence(chat.tg_chat_id, false) {
                    tracing::debug!(error = %e, "cannot record that the bot left a chat");
                }
                return Err(ToolError::denied("the bot cannot write to this chat"));
            }
            Err(TgError::Unauthorized) => return Err(not_connected()),
            Err(TgError::Timeout) => {
                return Err(ToolError::Backend(BackendError::Timeout(
                    "Telegram did not answer in time: the message may or may not have been delivered".into(),
                )));
            }
            Err(e @ (TgError::Network(_) | TgError::Server(_) | TgError::RetryAfter(_))) => {
                return Err(ToolError::Backend(BackendError::Network(e.to_string())));
            }
            // Checked before queueing; if Telegram still disagrees the caller gets a usable error.
            Err(TgError::BadRequest(m)) if m.to_ascii_lowercase().contains("too long") => {
                return Err(ToolError::invalid("text is too long for a Telegram message: split it into shorter ones"));
            }
            Err(e) => return Err(ToolError::Backend(BackendError::Other(e.to_string()))),
        };
        let bot = inner.store.telegram_bot().ok().flatten();
        let stored = inner.store.insert_telegram_message(&NewTelegramMessage {
            chat_id: chat.id.clone(),
            tg_message_id: sent.message_id,
            direction: TelegramDirection::Out,
            sender_tg_id: bot.as_ref().map(|b| b.id),
            sender_name: bot.as_ref().map(|b| b.name.clone()),
            sender_username: bot.map(|b| b.username),
            sender_is_bot: true,
            kind: TelegramMessageKind::Text,
            text,
            date: sent.date,
            reply_to_tg_message_id: reply_to,
            action_id: Some(action.id.clone()),
        });
        let message_id = match stored {
            Ok(m) => m.map(|m| m.id),
            Err(e) => {
                // The message is out: failing the action now would invite a second send.
                tracing::warn!(error = %e, "cannot store the sent Telegram message");
                None
            }
        };
        Ok(json!({ "sent": true, "chat": clean_label(&chat.title), "message_id": message_id, "date": sent.date }))
    }

    fn action_folder(&self, action: &Action) -> Result<Folder, ToolError> {
        let id = match (action.resource_kind, &action.resource_id) {
            (Some(ResourceKind::Folder), Some(id)) => id,
            _ => return Err(ToolError::invalid("the action has no folder")),
        };
        let folder = self
            .inner
            .store
            .get_folder(id)
            .map_err(|_| ToolError::not_found("the folder of this action no longer exists"))?;
        if !folder.enabled {
            return Err(ToolError::denied(format!("the folder '{}' has been disabled", folder.name)));
        }
        if let Some(key) = self.action_key(action)?
            && !key.scopes.folders.matches(&folder.id, &folder.tag_ids)
        {
            return Err(ToolError::denied(format!(
                "the API key '{}' may no longer use the folder '{}'",
                key.name, folder.name
            )));
        }
        if !folder.is_writable() {
            return Err(ToolError::Backend(flusso_core::BackendError::ReadOnly(format!(
                "the folder '{}' is now read only",
                folder.name
            ))));
        }
        Ok(folder)
    }

    /// Executes an approved action. The resource comes from the action (resolved and
    /// scope-checked at enqueue / edit time) and is re-checked for enabled / writable.
    pub(crate) async fn run_execute(&self, action: &Action) -> ToolOutcome {
        let inner = &self.inner;
        let raw = &action.args;
        let to_json = |v: &dyn erased::Ser| v.to_value();
        // Every tool below also resolves its account / folder, which re-checks the key's scope.
        self.action_key(action)?;
        match action.tool.as_str() {
            TELEGRAM_SEND_MESSAGE => self.send_telegram(action).await,
            MAIL_SEND | MAIL_SAVE_DRAFT => {
                let a: MailComposeArgs = args::parse(raw)?;
                let account = self.action_account(action)?;
                let mail = compose_outgoing(&account, &a)?;
                let secret = inner.mail_secret(&account)?;
                if action.tool == MAIL_SEND {
                    if !account.can_send {
                        return Err(ToolError::denied(format!("the account '{}' can no longer send", account.name)));
                    }
                    to_json(&inner.mail.send(&account, &secret, &mail).await?)
                } else {
                    to_json(&inner.mail.save_draft(&account, &secret, &mail).await?)
                }
            }
            MAIL_REPLY => {
                let a: MailReplyArgs = args::parse(raw)?;
                let account = self.action_account(action)?;
                if !account.can_send {
                    return Err(ToolError::denied(format!("the account '{}' can no longer send", account.name)));
                }
                let secret = inner.mail_secret(&account)?;
                let mail =
                    finalize_reply(inner.mail.prepare_reply(&account, &secret, &reply_request(&account, &a)?).await?);
                to_json(&inner.mail.send(&account, &secret, &mail).await?)
            }
            MAIL_MOVE => {
                let a: args::MailMoveArgs = args::parse(raw)?;
                let account = self.action_account(action)?;
                let secret = inner.mail_secret(&account)?;
                to_json(
                    &inner
                        .mail
                        .move_messages(&account, &secret, a.folder.trim(), &a.uids, a.destination.trim())
                        .await?,
                )
            }
            MAIL_SET_FLAGS => {
                let a: args::MailFlagsArgs = args::parse(raw)?;
                let account = self.action_account(action)?;
                let secret = inner.mail_secret(&account)?;
                let change = FlagChange { seen: a.seen, flagged: a.flagged };
                inner.mail.set_flags(&account, &secret, a.folder.trim(), &a.uids, &change).await?;
                Ok(json!({ "updated": a.uids.len(), "seen": a.seen, "flagged": a.flagged }))
            }
            MAIL_DELETE => {
                let a: args::MailDeleteArgs = args::parse(raw)?;
                let account = self.action_account(action)?;
                let secret = inner.mail_secret(&account)?;
                // Approved as "move to Trash": never expunge for good instead (e.g. the Trash
                // folder was renamed / re-detected since the preview).
                let target = inner.mail.delete_target(&account, &secret, a.folder.trim()).await?;
                if target.permanent && !approved_as_permanent(action) {
                    return Err(changed_since_approval(
                        "the messages would now be deleted permanently, but the approved action moved them to the Trash",
                    ));
                }
                to_json(&inner.mail.delete_messages(&account, &secret, a.folder.trim(), &a.uids).await?)
            }
            FILES_WRITE => {
                let a: args::FilesWriteArgs = args::parse(raw)?;
                let (path, data) = a.decode()?;
                let folder = self.action_folder(action)?;
                let handle = inner.folder_handle(&folder)?;
                let ctx = handle.ctx();
                // The approved diff must still describe the file being replaced.
                let overwrite = match file_preview(action) {
                    Some(p) => self.check_write_target(&ctx, &path, p).await?,
                    None => a.overwrite,
                };
                let options = WriteOptions { overwrite, create_parents: a.create_parents };
                to_json(&inner.storage.write(&ctx, &path, &data, &options).await?)
            }
            FILES_MKDIR => {
                let a: args::FilesMkdirArgs = args::parse(raw)?;
                let path = args::rel_path(&a.path, false)?;
                let folder = self.action_folder(action)?;
                let handle = inner.folder_handle(&folder)?;
                to_json(&inner.storage.mkdir(&handle.ctx(), &path, a.parents).await?)
            }
            FILES_MOVE => {
                let a: args::FilesMoveArgs = args::parse(raw)?;
                let from = args::rel_path(&a.from, false)?;
                let to = args::rel_path(&a.to, false)?;
                let folder = self.action_folder(action)?;
                let handle = inner.folder_handle(&folder)?;
                // Approved without "replaces the destination": never replace something that
                // appeared there afterwards.
                let overwrite = a.overwrite && operation_destructive(action).unwrap_or(true);
                to_json(&inner.storage.rename(&handle.ctx(), &from, &to, overwrite).await?)
            }
            FILES_DELETE => {
                let a: args::FilesDeleteArgs = args::parse(raw)?;
                let path = args::rel_path(&a.path, false)?;
                let folder = self.action_folder(action)?;
                let handle = inner.folder_handle(&folder)?;
                let ctx = handle.ctx();
                // Approved as "delete the file X": refuse if X is now a directory (or vice versa).
                let approved_dir = if preview_title_is(action, TITLE_DELETE_DIR) {
                    Some(true)
                } else if preview_title_is(action, TITLE_DELETE_FILE) {
                    Some(false)
                } else {
                    None
                };
                if let Some(approved_dir) = approved_dir
                    && let Some(now) = inner.storage.stat(&ctx, &path).await?
                    && (now.kind == FileKind::Dir) != approved_dir
                {
                    return Err(changed_since_approval(format!(
                        "'{path}' is now a {} but the approved action deleted a {}",
                        if approved_dir { "file" } else { "directory" },
                        if approved_dir { "directory" } else { "file" }
                    )));
                }
                inner.storage.delete(&ctx, &path, a.recursive).await?;
                Ok(json!({ "deleted": path, "folder": folder.name }))
            }
            other => Err(ToolError::invalid(format!("{other} is not an executive tool"))),
        }
    }

    /// Checks that the file is still in the state the approved preview showed and returns the
    /// `overwrite` flag to use: `false` for a creation (a file that appeared since is never
    /// replaced), `true` for an overwrite of the unchanged file.
    async fn check_write_target(&self, ctx: &StorageCtx<'_>, path: &str, p: &FilePreview) -> Result<bool, ToolError> {
        let storage = &self.inner.storage;
        match p.operation {
            FilePreviewOp::Create => Ok(false),
            FilePreviewOp::Overwrite => {
                let Some(now) = storage.stat(ctx, path).await? else {
                    return Err(changed_since_approval(format!("'{path}' no longer exists")));
                };
                if now.kind == FileKind::Dir {
                    return Err(changed_since_approval(format!("'{path}' is now a directory")));
                }
                let size_changed = matches!((p.old_size, now.size), (Some(a), Some(b)) if a != b);
                let time_changed = matches!((p.old_modified, now.modified), (Some(a), Some(b)) if a != b);
                if size_changed || time_changed {
                    return Err(changed_since_approval(format!("'{path}' was modified after the preview")));
                }
                if let Some(expected) = &p.old_sha256 {
                    let cur = storage.read(ctx, path, DIFF_MAX_BYTES + 1).await?;
                    if cur.truncated || &sha256_hex(&cur.data) != expected {
                        return Err(changed_since_approval(format!("'{path}' was modified after the preview")));
                    }
                }
                Ok(true)
            }
        }
    }
}

/// Where a `files_read` part starts in the bytes read from the start of the file: `offset`,
/// moved forward past UTF-8 continuation bytes (at most 3) so a text part never starts in the
/// middle of a character. Clamped to the data length.
fn read_start(data: &[u8], offset: u64) -> usize {
    let len = data.len();
    let mut start = usize::try_from(offset).unwrap_or(usize::MAX).min(len);
    let mut moved = 0;
    while start < len && moved < 3 && (data[start] & 0b1100_0000) == 0b1000_0000 {
        start += 1;
        moved += 1;
    }
    start
}

/// The action can no longer run as approved: the user must look at a new preview.
fn changed_since_approval(what: impl Into<String>) -> ToolError {
    ToolError::Backend(BackendError::Other(format!(
        "not executed: {} since it was approved. Ask again to get a new preview",
        what.into()
    )))
}

fn file_preview(action: &Action) -> Option<&FilePreview> {
    match &action.preview {
        Some(ActionPreview::File(p)) => Some(p),
        _ => None,
    }
}

fn preview_title_is(action: &Action, title: &str) -> bool {
    matches!(&action.preview, Some(ActionPreview::Operation(op)) if op.title == title)
}

/// The approved preview said the deletion is permanent. The title check covers actions queued
/// before `destructive_permanent` existed.
fn approved_as_permanent(action: &Action) -> bool {
    matches!(&action.preview, Some(ActionPreview::Operation(op))
        if op.destructive_permanent || op.title == TITLE_DELETE_PERMANENT)
}

fn operation_destructive(action: &Action) -> Option<bool> {
    match &action.preview {
        Some(ActionPreview::Operation(op)) => Some(op.destructive),
        _ => None,
    }
}

/// Tiny helper so receipts of different types serialize through one closure.
mod erased {
    use serde_json::Value;

    use crate::error::ToolError;

    pub trait Ser {
        fn to_value(&self) -> Result<Value, ToolError>;
    }

    impl<T: serde::Serialize> Ser for T {
        fn to_value(&self) -> Result<Value, ToolError> {
            serde_json::to_value(self).map_err(|e| ToolError::Core(e.into()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::read_start;

    #[test]
    fn read_parts_never_start_inside_a_character() {
        let data = "aé€b".as_bytes(); // a(1) é(2) €(3) b(1)
        assert_eq!(read_start(data, 0), 0);
        assert_eq!(read_start(data, 1), 1);
        assert_eq!(read_start(data, 2), 3, "inside é");
        assert_eq!(read_start(data, 4), 6, "inside €");
        assert_eq!(read_start(data, 99), 7, "past the end");
    }
}
