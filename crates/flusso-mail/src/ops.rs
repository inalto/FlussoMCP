//! IMAP operations on an authenticated session (folders, search, fetch, flags, move, append).

use std::collections::HashSet;
use std::time::{Duration, Instant};

use async_imap::Session;
use async_imap::imap_proto::NameAttribute;
use async_imap::types::{Capabilities, Capability, Fetch, Flag};
use flusso_core::backend::{
    BackendError, BackendResult, MailFolder, MailQuery, MailSummary, ReadMailOptions, SpecialUse,
};
use futures::TryStreamExt;

use crate::conn::ImapIo;
use crate::error::map_imap;
use crate::folders::{detect_special_use, find_special, prefer_attribute_special_uses, resolve_folder};
use crate::parse::{self, MsgMeta};
use crate::search::{build_criteria, effective_limit, quote_imap_string, uid_set};
use crate::utf7;

pub type Imap = Session<ImapIo>;

/// Time budget for the per-folder message counts of a folder listing.
const COUNT_BUDGET: Duration = Duration::from_secs(12);
const MAX_COUNTED_FOLDERS: usize = 80;
/// Message sets larger than this are rejected (keeps command lines and responses bounded).
pub const MAX_UIDS_PER_CALL: usize = 500;
const FETCH_SUMMARY_ITEMS: &str = "(UID FLAGS RFC822.SIZE INTERNALDATE BODYSTRUCTURE \
BODY.PEEK[HEADER.FIELDS (FROM TO CC SUBJECT DATE MESSAGE-ID REPLY-TO)])";

fn enc(name: &str) -> String {
    utf7::encode(name)
}

/// Whether the server advertises a capability (case-insensitive).
pub fn has_capability(caps: &Capabilities, name: &str) -> bool {
    caps.iter().any(|c| matches!(c, Capability::Atom(a) if a.eq_ignore_ascii_case(name)))
}

fn attr_to_use(a: &NameAttribute<'_>) -> Option<SpecialUse> {
    match a {
        NameAttribute::All => Some(SpecialUse::All),
        NameAttribute::Archive => Some(SpecialUse::Archive),
        NameAttribute::Drafts => Some(SpecialUse::Drafts),
        NameAttribute::Flagged => Some(SpecialUse::Flagged),
        NameAttribute::Junk => Some(SpecialUse::Junk),
        NameAttribute::Sent => Some(SpecialUse::Sent),
        NameAttribute::Trash => Some(SpecialUse::Trash),
        _ => None,
    }
}

/// Lists selectable folders with special-use detection (no message counts).
pub async fn list_folders_basic(s: &mut Imap) -> BackendResult<Vec<MailFolder>> {
    let names: Vec<_> =
        s.list(Some(""), Some("\"*\"")).await.map_err(map_imap)?.try_collect().await.map_err(map_imap)?;
    let mut found: Vec<(MailFolder, bool)> = Vec::with_capacity(names.len());
    for n in &names {
        if n.attributes().iter().any(|a| matches!(a, NameAttribute::NoSelect)) {
            continue;
        }
        let name = utf7::decode(n.name());
        let delimiter = n.delimiter().map(str::to_string);
        let attrs: Vec<SpecialUse> = n.attributes().iter().filter_map(attr_to_use).collect();
        let special_use = detect_special_use(&name, delimiter.as_deref(), &attrs);
        found.push((MailFolder { name, delimiter, special_use, total: None, unseen: None }, !attrs.is_empty()));
    }
    // A special use declared by the server (attribute) wins over name look-alikes: those lose
    // their special use, so `find_special` can never pick a plain folder called e.g. "Bin".
    let mut out = prefer_attribute_special_uses(found);
    out.sort_by_cached_key(sort_key);
    Ok(out)
}

fn sort_key(f: &MailFolder) -> (u8, String) {
    let rank = match f.special_use {
        Some(SpecialUse::Inbox) => 0,
        Some(SpecialUse::Drafts) => 1,
        Some(SpecialUse::Sent) => 2,
        Some(SpecialUse::Archive) => 3,
        Some(SpecialUse::Junk) => 4,
        Some(SpecialUse::Trash) => 5,
        Some(_) => 6,
        None => 7,
    };
    (rank, f.name.to_lowercase())
}

/// Lists folders and fills message counts within a time budget.
pub async fn list_folders_with_counts(s: &mut Imap) -> BackendResult<Vec<MailFolder>> {
    let mut folders = list_folders_basic(s).await?;
    let started = Instant::now();
    for f in folders.iter_mut().take(MAX_COUNTED_FOLDERS) {
        if started.elapsed() > COUNT_BUDGET {
            break;
        }
        if let Ok(mb) = s.status(enc(&f.name), "(MESSAGES UNSEEN)").await {
            f.total = Some(mb.exists);
            f.unseen = mb.unseen;
        }
    }
    Ok(folders)
}

async fn select_raw(s: &mut Imap, name: &str, writable: bool) -> BackendResult<()> {
    let r = if writable { s.select(enc(name)).await } else { s.examine(enc(name)).await };
    r.map(|_| ()).map_err(map_imap)
}

/// The server's own name for `requested` when it appears in `folders` (exact match, then a
/// case-insensitive match, then aliases such as `Trash`); otherwise `requested` unchanged.
/// Used before comparing folder names, since a server may accept `trash` for `Trash` on SELECT.
pub fn canonical_folder_name(folders: &[MailFolder], requested: &str) -> String {
    let requested = requested.trim();
    let requested = if requested.is_empty() { "INBOX" } else { requested };
    resolve_folder(folders, requested).map_or_else(|| requested.to_string(), |f| f.name.clone())
}

/// Where a deletion from `requested` goes: `(source, trash)`, both with the server's names.
/// The deletion is permanent when `source == trash`.
pub fn delete_target(folders: &[MailFolder], requested: &str) -> BackendResult<(String, String)> {
    let source = canonical_folder_name(folders, requested);
    if !source.eq_ignore_ascii_case("INBOX") && !folders.iter().any(|f| f.name == source) {
        let known: Vec<&str> = folders.iter().map(|f| f.name.as_str()).take(30).collect();
        return Err(BackendError::NotFound(format!(
            "folder '{}' does not exist (available: {})",
            requested.trim(),
            known.join(", ")
        )));
    }
    let trash = require_special(folders, SpecialUse::Trash, "Trash")?;
    Ok((source, trash))
}

/// Selects (or examines, read-only) a folder, resolving case differences and aliases such as
/// `Sent` / `Trash` when the exact name does not exist. Returns the real folder name.
pub async fn open_folder(s: &mut Imap, requested: &str, writable: bool) -> BackendResult<String> {
    let requested = requested.trim();
    let requested = if requested.is_empty() { "INBOX" } else { requested };
    match select_raw(s, requested, writable).await {
        Ok(()) => return Ok(requested.to_string()),
        Err(e @ (BackendError::Timeout(_) | BackendError::Network(_) | BackendError::InvalidInput(_))) => {
            return Err(e);
        }
        Err(_) => {}
    }
    let folders = list_folders_basic(s).await?;
    match resolve_folder(&folders, requested) {
        Some(f) => {
            let name = f.name.clone();
            select_raw(s, &name, writable).await?;
            Ok(name)
        }
        None => {
            let known: Vec<&str> = folders.iter().map(|f| f.name.as_str()).take(30).collect();
            Err(BackendError::NotFound(format!(
                "folder '{requested}' does not exist (available: {})",
                known.join(", ")
            )))
        }
    }
}

async fn collect_fetches<'a, S>(stream: S) -> BackendResult<Vec<Fetch>>
where
    S: futures::Stream<Item = async_imap::error::Result<Fetch>> + 'a,
{
    stream.try_collect().await.map_err(map_imap)
}

fn flags_of(f: &Fetch) -> (bool, bool) {
    let mut seen = false;
    let mut flagged = false;
    for fl in f.flags() {
        match fl {
            Flag::Seen => seen = true,
            Flag::Flagged => flagged = true,
            _ => {}
        }
    }
    (seen, flagged)
}

fn meta_of(folder: &str, f: &Fetch) -> Option<MsgMeta> {
    let uid = f.uid?;
    let (seen, flagged) = flags_of(f);
    Some(MsgMeta {
        folder: folder.to_string(),
        uid,
        seen,
        flagged,
        size: f.size.map(u64::from),
        internal_date: f.internal_date().map(|d| d.with_timezone(&chrono::Utc)),
        has_attachments: f.bodystructure().is_some_and(parse::bodystructure_has_attachment),
    })
}

/// Summaries of the given UIDs in the currently selected `folder`, in the order requested.
pub async fn fetch_summaries(s: &mut Imap, folder: &str, uids: &[u32]) -> BackendResult<Vec<MailSummary>> {
    if uids.is_empty() {
        return Ok(Vec::new());
    }
    let set = uid_set(uids)?;
    let stream = s.uid_fetch(set, FETCH_SUMMARY_ITEMS).await.map_err(map_imap)?;
    let fetches = collect_fetches(stream).await?;
    let mut by_uid: std::collections::HashMap<u32, MailSummary> = std::collections::HashMap::new();
    for f in &fetches {
        let Some(meta) = meta_of(folder, f) else { continue };
        let header = f.header().unwrap_or_default();
        let summary = match mail_parser::MessageParser::default().parse_headers(header) {
            Some(msg) => parse::summary_from_message(&msg, &meta, None),
            None => MailSummary {
                folder: meta.folder.clone(),
                uid: meta.uid,
                message_id: None,
                subject: String::new(),
                from: None,
                to: vec![],
                date: meta.internal_date,
                seen: meta.seen,
                flagged: meta.flagged,
                has_attachments: meta.has_attachments,
                size: meta.size,
                snippet: None,
            },
        };
        by_uid.insert(meta.uid, summary);
    }
    let mut out = Vec::with_capacity(uids.len());
    let mut seen_uids = HashSet::new();
    for u in uids {
        if seen_uids.insert(*u)
            && let Some(s) = by_uid.remove(u)
        {
            out.push(s);
        }
    }
    Ok(out)
}

/// `UID SEARCH` in the selected folder: UIDs newest first, capped by the query limit.
pub async fn search_uids(s: &mut Imap, q: &MailQuery) -> BackendResult<Vec<u32>> {
    let crit = build_criteria(q)?;
    let found = s.uid_search(&crit.command_args).await.map_err(map_imap)?;
    let mut uids: Vec<u32> = found.into_iter().collect();
    uids.sort_unstable_by(|a, b| b.cmp(a));
    uids.truncate(effective_limit(q.limit));
    Ok(uids)
}

/// A downloaded message with its server side metadata.
pub struct RawMessage {
    pub raw: Vec<u8>,
    pub meta: MsgMeta,
}

/// Downloads one message in full (read-only: `BODY.PEEK`). The folder must be selected.
pub async fn fetch_raw(s: &mut Imap, folder: &str, uid: u32) -> BackendResult<RawMessage> {
    let set = uid_set(&[uid])?;
    // size check first so that a huge message is never pulled into memory
    let stream = s.uid_fetch(&set, "(UID RFC822.SIZE)").await.map_err(map_imap)?;
    let sizes = collect_fetches(stream).await?;
    let Some(info) = sizes.iter().find(|f| f.uid == Some(uid)) else {
        return Err(BackendError::NotFound(format!("message {uid} not found in '{folder}'")));
    };
    if let Some(size) = info.size
        && u64::from(size) > parse::MAX_MESSAGE_BYTES
    {
        return Err(BackendError::TooLarge(format!(
            "message {uid} is {} MB; the limit is {} MB",
            size / 1024 / 1024,
            parse::MAX_MESSAGE_BYTES / 1024 / 1024
        )));
    }
    let stream =
        s.uid_fetch(&set, "(UID FLAGS RFC822.SIZE INTERNALDATE BODYSTRUCTURE BODY.PEEK[])").await.map_err(map_imap)?;
    let fetches = collect_fetches(stream).await?;
    let f = fetches
        .iter()
        .find(|f| f.uid == Some(uid))
        .ok_or_else(|| BackendError::NotFound(format!("message {uid} not found in '{folder}'")))?;
    let raw = f.body().ok_or_else(|| BackendError::Protocol("the server returned no message body".into()))?.to_vec();
    let meta = meta_of(folder, f).unwrap_or_else(|| MsgMeta { folder: folder.to_string(), uid, ..Default::default() });
    Ok(RawMessage { raw, meta })
}

/// Downloads and parses one message.
pub async fn read_message(
    s: &mut Imap,
    folder: &str,
    uid: u32,
    opts: &ReadMailOptions,
) -> BackendResult<flusso_core::backend::MailMessage> {
    let raw = fetch_raw(s, folder, uid).await?;
    let msg = parse::parse_raw(&raw.raw)?;
    Ok(parse::full_message(&msg, &raw.meta, opts))
}

/// UIDs among `uids` that exist in the selected folder.
pub async fn existing_uids(s: &mut Imap, uids: &[u32]) -> BackendResult<Vec<u32>> {
    if uids.len() > MAX_UIDS_PER_CALL {
        return Err(BackendError::InvalidInput(format!("at most {MAX_UIDS_PER_CALL} messages per call")));
    }
    let set = uid_set(uids)?;
    let found = s.uid_search(format!("UID {set}")).await.map_err(map_imap)?;
    let mut v: Vec<u32> = found.into_iter().collect();
    v.sort_unstable();
    Ok(v)
}

/// `UID STORE` of flags, consuming the untagged answers.
pub async fn store_flags(s: &mut Imap, set: &str, add: bool, flags: &str) -> BackendResult<()> {
    let op = if add { "+FLAGS.SILENT" } else { "-FLAGS.SILENT" };
    let stream = s.uid_store(set, format!("{op} ({flags})")).await.map_err(map_imap)?;
    let _ = collect_fetches(stream).await?;
    Ok(())
}

/// Permanently removes the given (already `\Deleted`) messages from the selected folder.
///
/// With UIDPLUS only those UIDs are expunged. Without it a plain `EXPUNGE` would also remove other
/// messages somebody flagged `\Deleted`, so it is only used when no other message carries the flag;
/// otherwise the messages stay flagged (hidden by most clients) and `false` is returned.
pub async fn expunge_uids(s: &mut Imap, uids: &[u32], caps: &Capabilities) -> BackendResult<bool> {
    let set = uid_set(uids)?;
    if has_capability(caps, "UIDPLUS") {
        let stream = s.uid_expunge(&set).await.map_err(map_imap)?;
        let _: Vec<u32> = stream.try_collect().await.map_err(map_imap)?;
        return Ok(true);
    }
    let flagged: HashSet<u32> = s.uid_search("DELETED").await.map_err(map_imap)?;
    let mine: HashSet<u32> = uids.iter().copied().collect();
    if flagged.is_subset(&mine) {
        let stream = s.expunge().await.map_err(map_imap)?;
        let _: Vec<u32> = stream.try_collect().await.map_err(map_imap)?;
        Ok(true)
    } else {
        tracing::warn!("EXPUNGE skipped: other messages are flagged \\Deleted and the server lacks UIDPLUS");
        Ok(false)
    }
}

/// Moves messages of the selected folder (MOVE, or COPY + delete + expunge).
///
/// Without MOVE, when the originals cannot be expunged (no UIDPLUS and other messages are
/// flagged `\Deleted`) an error says exactly what happened instead of reporting a move.
pub async fn move_uids(s: &mut Imap, uids: &[u32], destination: &str, caps: &Capabilities) -> BackendResult<()> {
    let set = uid_set(uids)?;
    let dest = enc(destination);
    if has_capability(caps, "MOVE") {
        return s.uid_mv(&set, &dest).await.map_err(map_imap);
    }
    s.uid_copy(&set, &dest).await.map_err(map_imap)?;
    store_flags(s, &set, true, "\\Deleted").await?;
    if !expunge_uids(s, uids, caps).await? {
        return Err(BackendError::Other(format!(
            "the messages were copied to '{destination}' and marked as deleted in the source folder, but they \
             could not be removed from it: the server lacks UIDPLUS and other messages there are also marked \
             as deleted"
        )));
    }
    Ok(())
}

/// `APPEND` a message to a folder.
pub async fn append(s: &mut Imap, folder: &str, flags: &str, data: &[u8]) -> BackendResult<()> {
    s.append(enc(folder), Some(flags), None, data).await.map_err(map_imap)
}

/// Finds the UID of a message by its Message-ID in the selected folder (newest match).
pub async fn find_uid_by_message_id(s: &mut Imap, message_id: &str) -> BackendResult<Option<u32>> {
    let q = format!("HEADER Message-ID {}", quote_imap_string(message_id)?);
    let found = s.uid_search(q).await.map_err(map_imap)?;
    Ok(found.into_iter().max())
}

/// The folder carrying a special use, or a `NotFound` error naming what is missing.
pub fn require_special(folders: &[MailFolder], usage: SpecialUse, label: &str) -> BackendResult<String> {
    find_special(folders, usage).map(|f| f.name.clone()).ok_or_else(|| {
        BackendError::NotFound(format!(
            "no {label} folder was detected on this account: create it, or mark an existing folder as the \
             {label} folder in the mail server or mail client settings"
        ))
    })
}
