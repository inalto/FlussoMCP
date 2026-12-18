//! In-memory fakes of the backends and a test harness around the engine.
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use flusso_core::backend::{
    ConnectionReport, DeleteReceipt, DeleteTarget, DraftReceipt, FileBytes, FileEntry, FileKind, FileSearchHit,
    FileSearchQuery, FileStat, FlagChange, MailFolder, MailMessage, MailQuery, MailSummary, MoveReceipt, OutgoingMail,
    ReadMailOptions, ReplyMode, ReplyRequest, SendReceipt, WriteOptions, file_name_of, parent_rel_path,
};
use flusso_core::models::{
    ApiKey, ApiKeyInput, ApiKeyScopes, CATEGORY_ARCHIVE_ID, CATEGORY_DOCUMENTS_ID, Folder, FolderAccess, FolderConfig,
    FolderInput, LocalConfig, MailAccount, MailAccountInput, MailAddress, MailSecurity, SettingsPatch, mail_secret_ref,
};
use flusso_core::{BackendError, BackendResult, EventBus, MailBackend, SecretVault, StorageBackend, StorageCtx, Store};
use flusso_engine::Engine;

pub const MAIL_PASSWORD: &str = "hunter2-very-secret";

// ---------------------------------------------------------------------------------------------
// Fake mail
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
pub struct FakeMail {
    pub sent: Mutex<Vec<OutgoingMail>>,
    pub drafts: Mutex<Vec<OutgoingMail>>,
    pub moved: Mutex<Vec<(String, Vec<u32>, String)>>,
    pub flagged: Mutex<Vec<(Vec<u32>, FlagChange)>>,
    pub deleted: Mutex<Vec<(String, Vec<u32>)>>,
    pub secrets: Mutex<Vec<String>>,
    /// UIDs that do not exist in any folder.
    pub absent_uids: Mutex<Vec<u32>>,
    /// Folder (case-insensitive) detected as the Trash; deleting from it is permanent.
    pub trash: Mutex<Option<String>>,
}

fn summary(folder: &str, uid: u32) -> MailSummary {
    MailSummary {
        folder: folder.to_owned(),
        uid,
        message_id: Some(format!("<m{uid}@example.com>")),
        subject: format!("Original {uid}"),
        from: Some(MailAddress { name: Some("Boss".into()), email: "boss@example.com".into() }),
        to: vec![MailAddress { name: None, email: "me@example.com".into() }],
        date: None,
        seen: false,
        flagged: false,
        has_attachments: false,
        size: Some(1000),
        snippet: Some("Hello".into()),
    }
}

impl FakeMail {
    fn seen(&self, secret: &str) {
        self.secrets.lock().unwrap().push(secret.to_owned());
    }
}

#[async_trait]
impl MailBackend for FakeMail {
    async fn test_connection(&self, _a: &MailAccount, secret: &str) -> BackendResult<ConnectionReport> {
        self.seen(secret);
        if secret == MAIL_PASSWORD {
            Ok(ConnectionReport { message: "IMAP e SMTP ok".into(), latency_ms: 5, details: vec!["IMAP ok".into()] })
        } else {
            Err(BackendError::AuthFailed("wrong password".into()))
        }
    }
    async fn list_folders(&self, _a: &MailAccount, secret: &str) -> BackendResult<Vec<MailFolder>> {
        self.seen(secret);
        Ok(vec![MailFolder {
            name: "INBOX".into(),
            delimiter: Some("/".into()),
            special_use: None,
            total: Some(2),
            unseen: Some(1),
        }])
    }
    async fn search(&self, _a: &MailAccount, secret: &str, q: &MailQuery) -> BackendResult<Vec<MailSummary>> {
        self.seen(secret);
        let folder = q.folder.clone().unwrap_or_else(|| "INBOX".into());
        Ok((1..=2).map(|u| summary(&folder, u)).take(q.limit as usize).collect())
    }
    async fn fetch_summaries(
        &self,
        _a: &MailAccount,
        _s: &str,
        folder: &str,
        uids: &[u32],
    ) -> BackendResult<Vec<MailSummary>> {
        let absent = self.absent_uids.lock().unwrap().clone();
        Ok(uids.iter().filter(|u| !absent.contains(u)).map(|u| summary(folder, *u)).collect())
    }
    async fn delete_target(&self, _a: &MailAccount, _s: &str, folder: &str) -> BackendResult<DeleteTarget> {
        let trash = self.trash.lock().unwrap().clone().unwrap_or_else(|| "Trash".into());
        let permanent = folder.trim().eq_ignore_ascii_case(&trash);
        let folder = if permanent { trash.clone() } else { folder.trim().to_owned() };
        Ok(DeleteTarget { folder, trash_folder: trash, permanent })
    }
    async fn read(
        &self,
        _a: &MailAccount,
        _s: &str,
        folder: &str,
        uid: u32,
        _o: &ReadMailOptions,
    ) -> BackendResult<MailMessage> {
        Ok(MailMessage {
            summary: summary(folder, uid),
            cc: vec![],
            bcc: vec![],
            reply_to: vec![],
            in_reply_to: None,
            references: vec![],
            body_text: Some("Body".into()),
            body_html: None,
            body_truncated: false,
            attachments: vec![],
        })
    }
    async fn prepare_reply(&self, a: &MailAccount, _s: &str, r: &ReplyRequest) -> BackendResult<OutgoingMail> {
        let prefix = if r.mode == ReplyMode::Forward { "Fwd" } else { "Re" };
        let mut to = if r.mode == ReplyMode::Forward {
            vec![]
        } else {
            vec![MailAddress { name: Some("Boss".into()), email: "boss@example.com".into() }]
        };
        to.extend(r.to.iter().cloned());
        Ok(OutgoingMail {
            from: MailAddress { name: a.display_name.clone(), email: a.email.clone() },
            to,
            cc: r.cc.clone(),
            bcc: r.bcc.clone(),
            reply_to: vec![],
            subject: format!("{prefix}: Original {}", r.uid),
            body_text: format!("{}\n\n> Hello", r.body_text),
            body_html: None,
            in_reply_to: Some(format!("<m{}@example.com>", r.uid)),
            references: vec![],
            attachments: vec![],
        })
    }
    async fn send(&self, _a: &MailAccount, secret: &str, mail: &OutgoingMail) -> BackendResult<SendReceipt> {
        self.seen(secret);
        self.sent.lock().unwrap().push(mail.clone());
        Ok(SendReceipt {
            message_id: "<sent@example.com>".into(),
            accepted: mail.to.iter().map(|t| t.email.clone()).collect(),
            saved_to: Some("Sent".into()),
        })
    }
    async fn save_draft(&self, _a: &MailAccount, _s: &str, mail: &OutgoingMail) -> BackendResult<DraftReceipt> {
        self.drafts.lock().unwrap().push(mail.clone());
        Ok(DraftReceipt { folder: "Drafts".into(), uid: Some(7), message_id: "<d@example.com>".into() })
    }
    async fn move_messages(
        &self,
        _a: &MailAccount,
        _s: &str,
        folder: &str,
        uids: &[u32],
        dest: &str,
    ) -> BackendResult<MoveReceipt> {
        self.moved.lock().unwrap().push((folder.to_owned(), uids.to_vec(), dest.to_owned()));
        Ok(MoveReceipt { moved: uids.len() as u32, destination: dest.to_owned() })
    }
    async fn set_flags(&self, _a: &MailAccount, _s: &str, _f: &str, uids: &[u32], c: &FlagChange) -> BackendResult<()> {
        self.flagged.lock().unwrap().push((uids.to_vec(), *c));
        Ok(())
    }
    async fn delete_messages(
        &self,
        _a: &MailAccount,
        _s: &str,
        folder: &str,
        uids: &[u32],
    ) -> BackendResult<DeleteReceipt> {
        self.deleted.lock().unwrap().push((folder.to_owned(), uids.to_vec()));
        Ok(DeleteReceipt { deleted: uids.len() as u32, trash_folder: "Trash".into() })
    }
}

// ---------------------------------------------------------------------------------------------
// Fake storage (per folder id: files and directories in memory)
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
pub struct FakeStorage {
    files: Mutex<BTreeMap<(String, String), Vec<u8>>>,
    dirs: Mutex<BTreeSet<(String, String)>>,
    pub writes: AtomicUsize,
    pub write_delay: Mutex<Duration>,
}

fn entry(path: &str, kind: FileKind, size: Option<u64>) -> FileEntry {
    FileEntry { path: path.to_owned(), name: file_name_of(path).to_owned(), kind, size, modified: None, mime: None }
}

impl FakeStorage {
    pub fn put(&self, folder: &Folder, path: &str, data: &[u8]) {
        self.files.lock().unwrap().insert((folder.id.clone(), path.to_owned()), data.to_vec());
    }
    pub fn get(&self, folder: &Folder, path: &str) -> Option<Vec<u8>> {
        self.files.lock().unwrap().get(&(folder.id.clone(), path.to_owned())).cloned()
    }
    pub fn writes(&self) -> usize {
        self.writes.load(Ordering::SeqCst)
    }
    fn stat_inner(&self, fid: &str, path: &str) -> Option<FileEntry> {
        if path.is_empty() || self.dirs.lock().unwrap().contains(&(fid.to_owned(), path.to_owned())) {
            return Some(entry(path, FileKind::Dir, None));
        }
        self.files
            .lock()
            .unwrap()
            .get(&(fid.to_owned(), path.to_owned()))
            .map(|d| entry(path, FileKind::File, Some(d.len() as u64)))
    }
    fn ensure_parents(&self, fid: &str, path: &str) {
        let mut p = parent_rel_path(path).to_owned();
        let mut dirs = self.dirs.lock().unwrap();
        while !p.is_empty() {
            dirs.insert((fid.to_owned(), p.clone()));
            p = parent_rel_path(&p).to_owned();
        }
    }
    fn writable(ctx: &StorageCtx<'_>) -> BackendResult<()> {
        if ctx.folder.is_writable() { Ok(()) } else { Err(BackendError::ReadOnly(ctx.folder.name.clone())) }
    }
}

#[async_trait]
impl StorageBackend for FakeStorage {
    async fn test_connection(&self, _ctx: &StorageCtx<'_>) -> BackendResult<ConnectionReport> {
        Ok(ConnectionReport { message: "ok".into(), latency_ms: 1, details: vec![] })
    }
    async fn list(&self, ctx: &StorageCtx<'_>, path: &str) -> BackendResult<Vec<FileEntry>> {
        let fid = &ctx.folder.id;
        let mut out: Vec<FileEntry> = self
            .dirs
            .lock()
            .unwrap()
            .iter()
            .filter(|(f, p)| f == fid && parent_rel_path(p) == path)
            .map(|(_, p)| entry(p, FileKind::Dir, None))
            .collect();
        out.extend(
            self.files
                .lock()
                .unwrap()
                .iter()
                .filter(|((f, p), _)| f == fid && parent_rel_path(p) == path)
                .map(|((_, p), d)| entry(p, FileKind::File, Some(d.len() as u64))),
        );
        Ok(out)
    }
    async fn stat(&self, ctx: &StorageCtx<'_>, path: &str) -> BackendResult<Option<FileStat>> {
        Ok(self.stat_inner(&ctx.folder.id, path))
    }
    async fn read(&self, ctx: &StorageCtx<'_>, path: &str, max_bytes: u64) -> BackendResult<FileBytes> {
        let data = self.get(ctx.folder, path).ok_or_else(|| BackendError::NotFound(path.into()))?;
        let truncated = data.len() as u64 > max_bytes;
        let size = data.len() as u64;
        let data = data.into_iter().take(max_bytes as usize).collect();
        Ok(FileBytes { entry: entry(path, FileKind::File, Some(size)), data, truncated })
    }
    async fn search(&self, ctx: &StorageCtx<'_>, q: &FileSearchQuery) -> BackendResult<Vec<FileSearchHit>> {
        let needle = q.query.to_lowercase();
        Ok(self
            .files
            .lock()
            .unwrap()
            .iter()
            .filter(|((f, p), _)| f == &ctx.folder.id && file_name_of(p).to_lowercase().contains(&needle))
            .map(|((_, p), d)| FileSearchHit {
                entry: entry(p, FileKind::File, Some(d.len() as u64)),
                line: None,
                snippet: None,
            })
            .collect())
    }
    async fn write(&self, ctx: &StorageCtx<'_>, path: &str, data: &[u8], o: &WriteOptions) -> BackendResult<FileEntry> {
        Self::writable(ctx)?;
        let delay = *self.write_delay.lock().unwrap();
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        if self.get(ctx.folder, path).is_some() && !o.overwrite {
            return Err(BackendError::AlreadyExists(path.into()));
        }
        self.writes.fetch_add(1, Ordering::SeqCst);
        self.ensure_parents(&ctx.folder.id, path);
        self.put(ctx.folder, path, data);
        Ok(entry(path, FileKind::File, Some(data.len() as u64)))
    }
    async fn mkdir(&self, ctx: &StorageCtx<'_>, path: &str, _parents: bool) -> BackendResult<FileEntry> {
        Self::writable(ctx)?;
        self.ensure_parents(&ctx.folder.id, path);
        self.dirs.lock().unwrap().insert((ctx.folder.id.clone(), path.to_owned()));
        Ok(entry(path, FileKind::Dir, None))
    }
    async fn rename(&self, ctx: &StorageCtx<'_>, from: &str, to: &str, _o: bool) -> BackendResult<FileEntry> {
        Self::writable(ctx)?;
        let data = self
            .files
            .lock()
            .unwrap()
            .remove(&(ctx.folder.id.clone(), from.to_owned()))
            .ok_or_else(|| BackendError::NotFound(from.into()))?;
        let size = data.len() as u64;
        self.put(ctx.folder, to, &data);
        Ok(entry(to, FileKind::File, Some(size)))
    }
    async fn delete(&self, ctx: &StorageCtx<'_>, path: &str, _recursive: bool) -> BackendResult<()> {
        Self::writable(ctx)?;
        let removed = self.files.lock().unwrap().remove(&(ctx.folder.id.clone(), path.to_owned())).is_some()
            || self.dirs.lock().unwrap().remove(&(ctx.folder.id.clone(), path.to_owned()));
        if removed { Ok(()) } else { Err(BackendError::NotFound(path.into())) }
    }
}

// ---------------------------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------------------------

pub struct Harness {
    pub engine: Engine,
    pub store: Store,
    pub vault: SecretVault,
    pub events: EventBus,
    pub mail: Arc<FakeMail>,
    pub storage: Arc<FakeStorage>,
    pub account: MailAccount,
    /// Read-write folder "Docs".
    pub docs: Folder,
    /// Read-only folder "Archivio".
    pub archive: Folder,
}

pub fn mail_input(name: &str, email: &str, can_send: bool) -> MailAccountInput {
    MailAccountInput {
        name: name.into(),
        email: email.into(),
        display_name: Some("Mario Rossi".into()),
        username: email.into(),
        imap_host: "imap.example.com".into(),
        imap_port: 993,
        imap_security: MailSecurity::Tls,
        smtp_host: "smtp.example.com".into(),
        smtp_port: 465,
        smtp_security: MailSecurity::Tls,
        signature: Some("Mario Rossi\nUfficio".into()),
        can_send,
        enabled: true,
        tag_ids: None,
    }
}

fn folder_input(name: &str, category: &str, access: FolderAccess) -> FolderInput {
    FolderInput {
        category_id: category.into(),
        name: name.into(),
        config: FolderConfig::Local(LocalConfig { path: std::env::temp_dir().to_string_lossy().into_owned() }),
        access,
        enabled: true,
        tag_ids: None,
    }
}

pub fn harness() -> Harness {
    let store = Store::open_in_memory().unwrap();
    let vault = SecretVault::with_key(store.clone(), [9u8; 32]).unwrap();
    let account = store.create_mail_account(&mail_input("Lavoro", "mario@example.com", true)).unwrap();
    vault.put(&mail_secret_ref(&account.id), MAIL_PASSWORD).unwrap();
    store.set_mail_account_secret_ref(&account.id, Some(&mail_secret_ref(&account.id))).unwrap();
    let account = store.get_mail_account(&account.id).unwrap();
    let docs = store.create_folder(&folder_input("Docs", CATEGORY_DOCUMENTS_ID, FolderAccess::ReadWrite)).unwrap();
    let archive = store.create_folder(&folder_input("Archivio", CATEGORY_ARCHIVE_ID, FolderAccess::Read)).unwrap();
    let mail = Arc::new(FakeMail::default());
    let storage = Arc::new(FakeStorage::default());
    let events = EventBus::default();
    let engine = Engine::new(store.clone(), vault.clone(), mail.clone(), storage.clone(), events.clone());
    Harness { engine, store, vault, events, mail, storage, account, docs, archive }
}

/// Everything visible, executive calls allowed, approval inherited.
pub fn exec_scopes() -> ApiKeyScopes {
    ApiKeyScopes { allow_execute: true, ..ApiKeyScopes::default() }
}

impl Harness {
    pub fn key(&self, name: &str, scopes: ApiKeyScopes) -> (ApiKey, String) {
        let c = self
            .store
            .create_api_key(&ApiKeyInput { name: name.into(), scopes, note: None, expires_at: None })
            .unwrap();
        (c.key, c.plaintext)
    }

    pub fn set_wait(&self, seconds: u32) {
        self.store
            .update_settings(&SettingsPatch { approval_wait_seconds: Some(seconds), ..Default::default() })
            .unwrap();
    }

    pub fn pending_ids(&self) -> Vec<String> {
        use flusso_core::models::{ActionFilter, ActionStatus};
        self.store
            .list_actions(&ActionFilter {
                statuses: vec![ActionStatus::Pending],
                oldest_first: true,
                ..Default::default()
            })
            .unwrap()
            .items
            .into_iter()
            .map(|a| a.id)
            .collect()
    }

    /// Waits until at least one action is pending and returns its id.
    pub async fn wait_pending(&self) -> String {
        for _ in 0..500 {
            if let Some(id) = self.pending_ids().into_iter().next() {
                return id;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("no pending action appeared");
    }
}

mod telegram;
#[allow(unused_imports)]
pub use telegram::*;
