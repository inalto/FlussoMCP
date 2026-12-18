//! Running tools: read tools immediately, executive tools once approved (exactly once, from
//! [`Engine::execute_now`]).

use flusso_core::BackendError;
use flusso_core::backend::{
    FileContent, FileKind, FileSearchQuery, FlagChange, MailQuery, ReadMailOptions, StorageCtx, WriteOptions,
};
use flusso_core::models::{
    Action, ActionFilter, ActionPreview, ActionStatus, ApiKey, FilePreview, FilePreviewOp, Folder, GuidelineScope,
    MailAccount, ResourceKind,
};
use serde_json::{Value, json};

use crate::access::{self, CallContext, resolve_account, resolve_folder};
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
