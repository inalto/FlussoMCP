//! Who may see and use what: tool visibility for a key (scopes, tag filter, tool policy) and
//! resolution of mail accounts / folders with scope enforcement.

use std::collections::{BTreeSet, HashMap};

use flusso_core::models::{
    ApiKey, ApiKeyScopes, Folder, KeyApproval, MailAccount, Selector, TagTargetKind, TelegramChat, TelegramChatAccess,
    TelegramScope, ToolApproval, ToolInfo, ToolKind, ToolSettings,
};
use flusso_core::{Result, Store, now};

use crate::catalog::{self, ToolDef};
use crate::error::ToolError;

/// Who is calling and with which optional topic filter.
#[derive(Debug, Clone)]
pub struct CallContext {
    pub key: ApiKey,
    /// Tag ids from `?tags=` (`None` = no filter). An empty list means "only system tools".
    pub tag_filter: Option<Vec<String>>,
}

impl CallContext {
    pub fn new(key: ApiKey) -> Self {
        Self { key, tag_filter: None }
    }

    pub fn with_tag_filter(key: ApiKey, tag_ids: Option<Vec<String>>) -> Self {
        Self { key, tag_filter: tag_ids }
    }
}

/// A synthetic key that sees everything (guideline previews without a key).
pub fn unrestricted_key() -> ApiKey {
    ApiKey {
        id: "preview".into(),
        name: "Anteprima".into(),
        prefix: String::new(),
        scopes: ApiKeyScopes {
            tools: Selector::All,
            mail_accounts: Selector::All,
            folders: Selector::All,
            allow_execute: true,
            approval: KeyApproval::Inherit,
            telegram: TelegramScope { chats: Selector::All, read: true, send: true },
        },
        note: None,
        expires_at: None,
        last_used_at: None,
        revoked_at: None,
        created_at: now(),
    }
}

/// A catalog tool with its stored settings and effective tags.
#[derive(Debug, Clone)]
pub struct ToolView {
    pub def: &'static ToolDef,
    pub settings: ToolSettings,
    pub tag_ids: Vec<String>,
}

impl ToolView {
    pub fn info(&self) -> ToolInfo {
        ToolInfo {
            name: self.def.name.to_owned(),
            title: self.def.title.to_owned(),
            description: self.def.description.clone(),
            kind: self.def.kind,
            system: self.def.is_system(),
            enabled: self.def.is_system() || self.settings.enabled,
            approval: if self.def.is_execute() { self.settings.approval } else { ToolApproval::Ask },
            tag_ids: self.tag_ids.clone(),
            input_schema: self.def.input_schema.clone(),
        }
    }
}

/// Every catalog tool with settings and tags from the store. A tool never registered gets
/// default settings and its default tags.
pub fn load_tool_views(store: &Store) -> Result<Vec<ToolView>> {
    let settings: HashMap<String, ToolSettings> =
        store.list_tool_settings()?.into_iter().map(|s| (s.tool.clone(), s)).collect();
    let tags = store.tag_map(TagTargetKind::Tool)?;
    Ok(catalog::catalog()
        .iter()
        .map(|def| {
            let registered = settings.get(def.name);
            ToolView {
                def,
                settings: registered.cloned().unwrap_or_else(|| ToolSettings::default_for(def.name)),
                tag_ids: match (registered, tags.get(def.name)) {
                    (_, Some(t)) => t.clone(),
                    (Some(_), None) => Vec::new(),
                    (None, None) => def.default_tag_ids.iter().map(|s| (*s).to_owned()).collect(),
                },
            }
        })
        .collect())
}

/// Whether a key may use a tool, and why not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    Available,
    /// Out of the key's scope or of the `?tags=` filter: behaves as an unknown tool.
    Hidden,
    Disabled,
    Blocked,
    /// Executive tool and the key has `allow_execute = false`.
    ReadOnlyKey,
}

impl Availability {
    pub fn denial_message(self, tool: &str) -> Option<String> {
        match self {
            Self::Available | Self::Hidden => None,
            Self::Disabled => Some(format!("The tool {tool} has been disabled by the user.")),
            Self::Blocked => Some(format!("The user has blocked the tool {tool}: it cannot be used.")),
            Self::ReadOnlyKey => {
                Some(format!("This API key is read only: executive tools such as {tool} are not allowed."))
            }
        }
    }
}

pub fn availability(view: &ToolView, ctx: &CallContext) -> Availability {
    if view.def.is_system() {
        // System tools are always visible and cannot be disabled (DESIGN section 4).
        return Availability::Available;
    }
    let scopes = &ctx.key.scopes;
    if !scopes.tools.matches(view.def.name, &view.tag_ids) {
        return Availability::Hidden;
    }
    if let Some(filter) = &ctx.tag_filter
        && !view.tag_ids.iter().any(|t| filter.contains(t))
    {
        return Availability::Hidden;
    }
    if view.def.name.starts_with(catalog::TELEGRAM_TOOL_PREFIX) && !telegram_allows(scopes, view.def.name) {
        // Without the Telegram permission the tool does not exist for this key.
        return Availability::Hidden;
    }
    if !view.settings.enabled {
        return Availability::Disabled;
    }
    if view.def.kind == ToolKind::Execute {
        if view.settings.approval == ToolApproval::Block {
            return Availability::Blocked;
        }
        if !scopes.allow_execute {
            return Availability::ReadOnlyKey;
        }
    }
    Availability::Available
}

/// The Telegram permissions a tool needs, on top of the tool scope (DESIGN 11.10). Reading
/// and sending are separate: a key that may only propose messages cannot read conversations.
fn telegram_allows(scopes: &ApiKeyScopes, tool: &str) -> bool {
    let tg = &scopes.telegram;
    if tg.chats == Selector::None {
        return false;
    }
    match tool {
        catalog::names::TELEGRAM_LIST_CHATS => tg.read || tg.send,
        catalog::names::TELEGRAM_READ_MESSAGES => tg.read,
        catalog::names::TELEGRAM_SEND_MESSAGE => tg.send && scopes.allow_execute,
        _ => false,
    }
}

/// Tools the key can list and call.
pub fn visible_tools(store: &Store, ctx: &CallContext) -> Result<Vec<ToolView>> {
    Ok(load_tool_views(store)?.into_iter().filter(|v| availability(v, ctx) == Availability::Available).collect())
}

/// Mail accounts visible to a key (enabled and in scope).
pub fn visible_accounts(store: &Store, key: &ApiKey) -> Result<Vec<MailAccount>> {
    Ok(store
        .list_mail_accounts()?
        .into_iter()
        .filter(|a| a.enabled && key.scopes.mail_accounts.matches(&a.id, &a.tag_ids))
        .collect())
}

/// Folders visible to a key (enabled and in scope).
pub fn visible_folders(store: &Store, key: &ApiKey) -> Result<Vec<Folder>> {
    Ok(store
        .list_folders()?
        .into_iter()
        .filter(|f| f.enabled && key.scopes.folders.matches(&f.id, &f.tag_ids))
        .collect())
}

/// Telegram chats a key may use: allowed by the user and inside the key's chat selector.
pub fn visible_chats(store: &Store, key: &ApiKey) -> Result<Vec<TelegramChat>> {
    let tg = &key.scopes.telegram;
    Ok(store
        .list_telegram_chats()?
        .into_iter()
        .filter(|c| c.access == TelegramChatAccess::Allowed && tg.sees_chat(&c.id, &c.tag_ids))
        .collect())
}

/// Tags "visible" to a key: tags of its visible tools, plus those of its accounts / folders
/// when it has mail / file tools. With a `?tags=` filter, only the filtered ones (+ `sistema`).
pub fn visible_tag_ids(store: &Store, ctx: &CallContext, tools: &[ToolView]) -> Result<Vec<String>> {
    let mut set: BTreeSet<String> = BTreeSet::new();
    let mut has_mail = false;
    let mut has_files = false;
    let mut has_telegram = false;
    for t in tools {
        set.extend(t.tag_ids.iter().cloned());
        has_mail |= t.def.name.starts_with("mail_");
        has_files |= t.def.name.starts_with("files_");
        has_telegram |= t.def.name.starts_with(catalog::TELEGRAM_TOOL_PREFIX);
    }
    if has_mail {
        for a in visible_accounts(store, &ctx.key)? {
            set.extend(a.tag_ids);
        }
    }
    if has_files {
        for f in visible_folders(store, &ctx.key)? {
            set.extend(f.tag_ids);
        }
    }
    if has_telegram {
        for c in visible_chats(store, &ctx.key)? {
            set.extend(c.tag_ids);
        }
    }
    if let Some(filter) = &ctx.tag_filter {
        let system_tags: BTreeSet<String> =
            tools.iter().filter(|t| t.def.is_system()).flat_map(|t| t.tag_ids.iter().cloned()).collect();
        set.retain(|t| filter.contains(t) || system_tags.contains(t));
    }
    Ok(set.into_iter().collect())
}

/// Picks the item named `needle` among the ones in the key's scope: by id first, then by the
/// given names (case-insensitive). Items outside the scope are never considered, so a name
/// that an out-of-scope item shares cannot shadow the in-scope one. Several matches by name
/// is an error that lists their ids (never a silent first match).
fn pick_by_name<'a, T>(
    items: &'a [T],
    needle: &str,
    id: impl Fn(&T) -> &str,
    names: &[&dyn Fn(&T) -> &str],
    what: &str,
) -> std::result::Result<Option<&'a T>, ToolError> {
    if let Some(found) = items.iter().find(|i| id(i) == needle) {
        return Ok(Some(found));
    }
    for name in names {
        let matches: Vec<&T> = items.iter().filter(|i| name(i).eq_ignore_ascii_case(needle)).collect();
        match matches.len() {
            0 => continue,
            1 => return Ok(Some(matches[0])),
            _ => {
                let ids: Vec<&str> = matches.iter().map(|i| id(i)).collect();
                return Err(ToolError::invalid(format!(
                    "'{needle}' matches more than one {what}: use its id instead (one of: {})",
                    ids.join(", ")
                )));
            }
        }
    }
    Ok(None)
}

/// Finds a mail account by id, name or address among those in the key's scope and enforces
/// enabled.
pub fn resolve_account(store: &Store, key: &ApiKey, input: &str) -> std::result::Result<MailAccount, ToolError> {
    let needle = input.trim();
    let accounts: Vec<MailAccount> = store
        .list_mail_accounts()?
        .into_iter()
        .filter(|a| key.scopes.mail_accounts.matches(&a.id, &a.tag_ids))
        .collect();
    let not_found = || {
        ToolError::not_found(format!(
            "mail account '{needle}' not found or not accessible with this API key (see mail_list_accounts)"
        ))
    };
    let account = pick_by_name(
        &accounts,
        needle,
        |a: &MailAccount| a.id.as_str(),
        &[&|a: &MailAccount| a.name.as_str(), &|a: &MailAccount| a.email.as_str()],
        "mail account",
    )?
    .ok_or_else(not_found)?;
    if !account.enabled {
        return Err(ToolError::denied(format!("the mail account '{}' is disabled by the user", account.name)));
    }
    Ok(account.clone())
}

/// Finds a folder by id or name and enforces enabled + key scope (+ write access).
pub fn resolve_folder(
    store: &Store,
    key: &ApiKey,
    input: &str,
    need_write: bool,
) -> std::result::Result<Folder, ToolError> {
    let needle = input.trim();
    let not_found = || {
        ToolError::not_found(format!(
            "folder '{needle}' not found or not accessible with this API key (see files_list_roots)"
        ))
    };
    let folders: Vec<Folder> =
        store.list_folders()?.into_iter().filter(|f| key.scopes.folders.matches(&f.id, &f.tag_ids)).collect();
    let folder =
        pick_by_name(&folders, needle, |f: &Folder| f.id.as_str(), &[&|f: &Folder| f.name.as_str()], "folder")?
            .ok_or_else(not_found)?;
    if !folder.enabled {
        return Err(ToolError::denied(format!("the folder '{}' is disabled by the user", folder.name)));
    }
    if need_write && !folder.is_writable() {
        return Err(ToolError::Backend(flusso_core::BackendError::ReadOnly(format!(
            "the folder '{}' is read only: writing, moving and deleting are not allowed",
            folder.name
        ))));
    }
    Ok(folder.clone())
}

/// Finds a Telegram chat by id or name among the allowed chats in the key's scope. Pending and
/// blocked chats do not exist for the AI.
pub fn resolve_chat(store: &Store, key: &ApiKey, input: &str) -> std::result::Result<TelegramChat, ToolError> {
    let needle = input.trim();
    let chats = visible_chats(store, key)?;
    pick_by_name(
        &chats,
        needle,
        |c: &TelegramChat| c.id.as_str(),
        &[&|c: &TelegramChat| c.title.as_str(), &|c: &TelegramChat| c.username.as_deref().unwrap_or("\u{0}")],
        "Telegram chat",
    )?
    .cloned()
    .ok_or_else(|| {
        ToolError::not_found(format!(
            "Telegram chat '{needle}' not found or not accessible with this API key (see telegram_list_chats)"
        ))
    })
}

/// Re-checks, right before an approved action runs, that the key that asked for it may still
/// do so: it exists, is not revoked or expired, may still execute this tool, and the tool is
/// still enabled and not blocked. An approval does not outlive the key's permissions.
pub fn key_may_still_execute(store: &Store, key_id: &str, tool: &str) -> std::result::Result<ApiKey, ToolError> {
    let key = store
        .get_api_key(key_id)
        .map_err(|_| ToolError::denied("the API key that asked for this action has been deleted"))?;
    if key.revoked_at.is_some() {
        return Err(ToolError::denied(format!("the API key '{}' has been revoked", key.name)));
    }
    if key.expires_at.is_some_and(|t| t <= now()) {
        return Err(ToolError::denied(format!("the API key '{}' has expired", key.name)));
    }
    let view = load_tool_views(store)?
        .into_iter()
        .find(|v| v.def.name == tool)
        .ok_or_else(|| ToolError::invalid(format!("unknown tool {tool}")))?;
    let ctx = CallContext::new(key);
    match availability(&view, &ctx) {
        Availability::Available => Ok(ctx.key),
        Availability::Hidden => {
            Err(ToolError::denied(format!("the API key '{}' may no longer use the tool {tool}", ctx.key.name)))
        }
        other => Err(ToolError::denied(other.denial_message(tool).unwrap_or_default())),
    }
}
