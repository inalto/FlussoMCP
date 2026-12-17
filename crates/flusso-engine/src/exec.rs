//! Running tools: read tools immediately, executive tools once approved (exactly once, from
//! [`Engine::execute_now`]).

use flusso_core::backend::{FileContent, FileSearchQuery, FlagChange, MailQuery, ReadMailOptions, WriteOptions};
use flusso_core::models::{Action, ActionFilter, ActionStatus, Folder, GuidelineScope, MailAccount, ResourceKind};
use serde_json::{Value, json};

use crate::access::{self, CallContext, resolve_account, resolve_folder};
use crate::args::{self, MailComposeArgs, MailReplyArgs};
use crate::catalog::ToolDef;
use crate::catalog::names::*;
use crate::engine::{Engine, ToolResult, action_status_json};
use crate::error::ToolError;
use crate::preview::{compose_outgoing, reply_request};

const DEFAULT_SEARCH_LIMIT: u32 = 20;
const DEFAULT_READ_BYTES: u64 = 256 * 1024;
const MAX_READ_BYTES: u64 = 5 * 1024 * 1024;
const DEFAULT_BODY_CHARS: usize = 20_000;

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
                    limit: a.limit.unwrap_or(DEFAULT_SEARCH_LIMIT),
                };
                let messages = inner.mail.search(&account, &secret, &query).await?;
                Ok(json!({
                    "account": account.name,
                    "folder": a.folder,
                    "count": messages.len(),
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
                Ok(json!({ "folder": folder.name, "path": path, "entries": entries }))
            }
            FILES_READ => {
                let a: args::FilesReadArgs = args::parse(raw)?;
                let path = args::rel_path(&a.path, false)?;
                let max = a.max_bytes.unwrap_or(DEFAULT_READ_BYTES).clamp(1, MAX_READ_BYTES);
                let folder = resolve_folder(store, key, &a.folder, false)?;
                let handle = inner.folder_handle(&folder)?;
                let bytes = inner.storage.read(&handle.ctx(), &path, max).await?;
                let content = FileContent::from_bytes(&bytes, a.allow_base64).ok_or_else(|| {
                    ToolError::invalid(format!(
                        "'{path}' is a binary file; call files_read again with allow_base64: true to get it as base64"
                    ))
                })?;
                let mut v = serde_json::to_value(content).map_err(|e| ToolError::Core(e.into()))?;
                v["folder"] = json!(folder.name);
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
                let hits = inner.storage.search(&handle.ctx(), &q).await?;
                Ok(json!({ "folder": folder.name, "count": hits.len(), "hits": hits }))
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
        Ok(account)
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
        match action.tool.as_str() {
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
                let mail = inner.mail.prepare_reply(&account, &secret, &reply_request(&account, &a)?).await?;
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
                to_json(&inner.mail.delete_messages(&account, &secret, a.folder.trim(), &a.uids).await?)
            }
            FILES_WRITE => {
                let a: args::FilesWriteArgs = args::parse(raw)?;
                let (path, data) = a.decode()?;
                let folder = self.action_folder(action)?;
                let handle = inner.folder_handle(&folder)?;
                let options = WriteOptions { overwrite: a.overwrite, create_parents: a.create_parents };
                to_json(&inner.storage.write(&handle.ctx(), &path, &data, &options).await?)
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
                to_json(&inner.storage.rename(&handle.ctx(), &from, &to, a.overwrite).await?)
            }
            FILES_DELETE => {
                let a: args::FilesDeleteArgs = args::parse(raw)?;
                let path = args::rel_path(&a.path, false)?;
                let folder = self.action_folder(action)?;
                let handle = inner.folder_handle(&folder)?;
                inner.storage.delete(&handle.ctx(), &path, a.recursive).await?;
                Ok(json!({ "deleted": path, "folder": folder.name }))
            }
            other => Err(ToolError::invalid(format!("{other} is not an executive tool"))),
        }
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
