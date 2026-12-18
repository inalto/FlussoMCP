//! Google Drive (API v3) backend.
//!
//! Paths are resolved by walking names from the configured root folder id (`root` = My Drive).
//! Drive allows several items with the same name in a folder: resolution is deterministic, the
//! item created first wins (for intermediate segments folders are preferred). Listings show
//! every item, so duplicates appear with the same path.
//!
//! Google Docs, Sheets, Slides and Drawings are exported on read (plain text, CSV, plain text,
//! SVG); they cannot be overwritten. Deleting moves items to the Drive trash (never permanent).
//!
//! Access tokens are refreshed automatically (before expiry, and once more on a 401); every
//! refreshed credential is handed to the [`SecretSink`] right away.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use flusso_core::backend::{
    ConnectionReport, FileBytes, FileEntry, FileKind, FileSearchHit, FileSearchQuery, SecretSink, WriteOptions,
    file_name_of, join_rel_path, normalize_rel_path, parent_rel_path,
};
use flusso_core::models::GdriveConfig;
use flusso_core::{BackendError, BackendResult, Timestamp};
use reqwest::header::{CONTENT_TYPE, LOCATION, RANGE};
use reqwest::{Client, RequestBuilder, Response, StatusCode};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::json;

use crate::gdrive_oauth::{GdriveEndpoints, GdriveSecret, refresh_access_token};
use crate::http::{self, map_reqwest, read_capped};
use crate::names::{self, NameMatcher};

const FOLDER_MIME: &str = "application/vnd.google-apps.folder";
const GOOGLE_APPS_PREFIX: &str = "application/vnd.google-apps.";
const FILE_FIELDS: &str = "id,name,mimeType,size,modifiedTime,createdTime,parents,driveId";
/// Uploads up to this size use a single multipart request, larger ones a resumable session.
const MULTIPART_LIMIT: usize = 5 * 1024 * 1024;
/// Maximum entries returned by a listing.
const LIST_MAX_ENTRIES: usize = 10_000;
/// Search: candidates examined, parent lookups and time budget.
const SEARCH_MAX_CANDIDATES: usize = 2_000;
const SEARCH_MAX_LOOKUPS: usize = 300;
const SEARCH_TIME_BUDGET: Duration = Duration::from_secs(20);
const SEARCH_MAX_DEPTH: usize = 32;
/// Most folders a name search lists (breadth first from the start folder).
const SEARCH_MAX_FOLDERS: usize = 500;
/// MIME reported for an exported Google Sheet: the CSV export holds only the first sheet, and
/// the parameter says so to whoever reads the file.
const SHEET_EXPORT_MIME: &str = "text/csv; x-export=first-sheet-only";

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveFile {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    mime_type: String,
    /// Int64 as a JSON string; absent for Google Docs and folders.
    #[serde(default)]
    size: Option<String>,
    #[serde(default)]
    modified_time: Option<String>,
    #[serde(default)]
    created_time: Option<String>,
    #[serde(default)]
    parents: Vec<String>,
    #[serde(default)]
    drive_id: Option<String>,
}

impl DriveFile {
    fn is_folder(&self) -> bool {
        self.mime_type == FOLDER_MIME
    }
    fn is_google_native(&self) -> bool {
        self.mime_type.starts_with(GOOGLE_APPS_PREFIX) && !self.is_folder()
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileList {
    #[serde(default)]
    files: Vec<DriveFile>,
    #[serde(default)]
    next_page_token: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ApiErrorBody {
    error: ApiError,
}

#[derive(Debug, Deserialize)]
struct ApiError {
    #[serde(default)]
    message: String,
    #[serde(default)]
    errors: Vec<ApiErrorItem>,
}

#[derive(Debug, Deserialize)]
struct ApiErrorItem {
    #[serde(default)]
    reason: String,
}

/// Export format used to read a Google native document.
fn export_mime(mime: &str) -> Option<&'static str> {
    match mime {
        "application/vnd.google-apps.document" => Some("text/plain"),
        "application/vnd.google-apps.spreadsheet" => Some("text/csv"),
        "application/vnd.google-apps.presentation" => Some("text/plain"),
        "application/vnd.google-apps.drawing" => Some("image/svg+xml"),
        "application/vnd.google-apps.script" => Some("application/vnd.google-apps.script+json"),
        _ => None,
    }
}

/// Escapes a value for a Drive `q` string literal.
fn q_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "\\'")
}

fn parse_ts(s: Option<&str>) -> Option<Timestamp> {
    chrono::DateTime::parse_from_rfc3339(s?).ok().map(|d| d.with_timezone(&chrono::Utc))
}

/// Deterministic pick among same-named siblings: folders first when a folder is needed, then
/// oldest creation, then id.
fn pick(mut candidates: Vec<DriveFile>, name: &str, want_folder: bool) -> Option<DriveFile> {
    let exact: Vec<DriveFile> = candidates.iter().filter(|f| f.name == name).cloned().collect();
    if !exact.is_empty() {
        candidates = exact;
    }
    candidates.sort_by(|a, b| {
        let ka = (want_folder && !a.is_folder(), a.created_time.as_deref().unwrap_or(""), a.id.as_str());
        let kb = (want_folder && !b.is_folder(), b.created_time.as_deref().unwrap_or(""), b.id.as_str());
        ka.cmp(&kb)
    });
    candidates.into_iter().next()
}

/// A Drive folder bound to one request context.
pub struct Drive<'a> {
    client: &'a Client,
    ep: &'a GdriveEndpoints,
    client_id: &'a str,
    root_id: String,
    secret: Mutex<GdriveSecret>,
    sink: &'a dyn SecretSink,
    writable: bool,
}

/// A resolved path: the item and the id of the folder it was found in (`None` for the root).
struct Resolved {
    file: DriveFile,
    parent_id: Option<String>,
}

impl<'a> Drive<'a> {
    pub fn new(
        client: &'a Client,
        ep: &'a GdriveEndpoints,
        cfg: &'a GdriveConfig,
        secret: Option<&str>,
        sink: &'a dyn SecretSink,
        writable: bool,
    ) -> BackendResult<Self> {
        let raw = secret
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| BackendError::Secret("Google Drive is not connected: authorize the account".into()))?;
        let secret = GdriveSecret::parse(raw)?;
        if cfg.client_id.trim().is_empty() {
            return Err(BackendError::InvalidInput("the Google client ID is empty".into()));
        }
        let root_id = match cfg.root_folder_id.trim() {
            "" => "root".to_owned(),
            id if id.contains(['\'', '\\', '/']) => {
                return Err(BackendError::InvalidInput("invalid Google Drive folder id".into()));
            }
            id => id.to_owned(),
        };
        Ok(Self { client, ep, client_id: cfg.client_id.trim(), root_id, secret: Mutex::new(secret), sink, writable })
    }

    fn lock_secret(&self) -> MutexGuard<'_, GdriveSecret> {
        self.secret.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn ensure_writable(&self) -> BackendResult<()> {
        if self.writable { Ok(()) } else { Err(BackendError::ReadOnly("this folder is read only".into())) }
    }

    // ---------------------------------------------------------------------------------------
    // Auth and HTTP
    // ---------------------------------------------------------------------------------------

    async fn token(&self, force_refresh: bool) -> BackendResult<String> {
        let current = {
            let guard = self.lock_secret();
            if !force_refresh && let Some(token) = guard.valid_access_token(flusso_core::now()) {
                return Ok(token.to_owned());
            }
            guard.clone()
        };
        let updated = refresh_access_token(self.client, self.ep, self.client_id, &current).await?;
        let token = updated
            .access_token
            .clone()
            .ok_or_else(|| BackendError::Protocol("Google returned no access token".into()))?;
        match updated.to_json() {
            Ok(json) => {
                if let Err(e) = self.sink.update_secret(&json) {
                    tracing::warn!("could not store the refreshed Google credential: {e}");
                }
            }
            Err(e) => tracing::warn!("could not serialise the refreshed Google credential: {e}"),
        }
        *self.lock_secret() = updated;
        Ok(token)
    }

    /// Sends a request built by `build` with a bearer token; on 401 refreshes once and retries.
    async fn send(&self, build: impl Fn(&str) -> RequestBuilder) -> BackendResult<Response> {
        let token = self.token(false).await?;
        let resp = build(&token).send().await.map_err(map_reqwest)?;
        if resp.status() != StatusCode::UNAUTHORIZED {
            return Ok(resp);
        }
        let token = self.token(true).await?;
        build(&token).send().await.map_err(map_reqwest)
    }

    async fn json<T: DeserializeOwned>(&self, resp: Response, what: &str) -> BackendResult<T> {
        if !resp.status().is_success() {
            return Err(api_error(resp, what).await);
        }
        let (body, truncated) = read_capped(resp, 32 * 1024 * 1024).await?;
        if truncated {
            return Err(BackendError::TooLarge(format!("the answer for {what} is too large")));
        }
        serde_json::from_slice(&body).map_err(|e| BackendError::Protocol(format!("unexpected Drive answer: {e}")))
    }

    fn api(&self, path: &str) -> String {
        format!("{}{path}", self.ep.api_base)
    }

    async fn get_file(&self, id: &str, what: &str) -> BackendResult<DriveFile> {
        let url = self.api(&format!("/files/{id}"));
        let resp = self
            .send(|t| {
                self.client.get(&url).bearer_auth(t).query(&[("fields", FILE_FIELDS), ("supportsAllDrives", "true")])
            })
            .await?;
        self.json(resp, what).await
    }

    async fn list_page(
        &self,
        q: &str,
        page_token: Option<&str>,
        page_size: u32,
        corpora: Option<(&str, &str)>,
    ) -> BackendResult<FileList> {
        let url = self.api("/files");
        let fields = format!("nextPageToken,files({FILE_FIELDS})");
        let page_size = page_size.to_string();
        let resp = self
            .send(|t| {
                let mut req = self.client.get(&url).bearer_auth(t).query(&[
                    ("q", q),
                    ("fields", fields.as_str()),
                    ("pageSize", page_size.as_str()),
                    ("supportsAllDrives", "true"),
                    ("includeItemsFromAllDrives", "true"),
                ]);
                if let Some(token) = page_token {
                    req = req.query(&[("pageToken", token)]);
                }
                if let Some((corpora, drive_id)) = corpora {
                    req = req.query(&[("corpora", corpora), ("driveId", drive_id)]);
                }
                req
            })
            .await?;
        self.json(resp, "the Drive listing").await
    }

    async fn children_named(&self, parent_id: &str, name: &str) -> BackendResult<Vec<DriveFile>> {
        let q = format!("'{}' in parents and name = '{}' and trashed = false", q_escape(parent_id), q_escape(name));
        Ok(self.list_page(&q, None, 100, None).await?.files)
    }

    async fn has_children(&self, id: &str) -> BackendResult<bool> {
        let q = format!("'{}' in parents and trashed = false", q_escape(id));
        Ok(!self.list_page(&q, None, 1, None).await?.files.is_empty())
    }

    // ---------------------------------------------------------------------------------------
    // Path resolution
    // ---------------------------------------------------------------------------------------

    async fn resolve(&self, rel: &str) -> BackendResult<Option<Resolved>> {
        if rel.is_empty() {
            let root = self.get_file(&self.root_id, "the root folder").await.map_err(|e| match e {
                BackendError::NotFound(_) => BackendError::NotFound("the configured Drive root folder".into()),
                other => other,
            })?;
            if !root.is_folder() {
                return Err(BackendError::InvalidInput("the configured Drive root is not a folder".into()));
            }
            return Ok(Some(Resolved { file: root, parent_id: None }));
        }
        let segments: Vec<&str> = rel.split('/').collect();
        let mut parent = self.root_id.clone();
        for (i, seg) in segments.iter().enumerate() {
            let last = i + 1 == segments.len();
            let found = pick(self.children_named(&parent, seg).await?, seg, !last);
            match found {
                None => return Ok(None),
                Some(file) if last => return Ok(Some(Resolved { file, parent_id: Some(parent) })),
                Some(file) if file.is_folder() => parent = file.id,
                Some(_) => return Ok(None),
            }
        }
        Ok(None)
    }

    async fn resolve_dir(&self, rel: &str, create: bool) -> BackendResult<DriveFile> {
        match self.resolve(rel).await? {
            Some(r) if r.file.is_folder() => Ok(r.file),
            Some(_) => Err(BackendError::InvalidInput(format!("{rel} is not a folder"))),
            None if create => self.mkdir_p(rel).await,
            None => Err(BackendError::NotFound(format!("folder {rel} does not exist"))),
        }
    }

    async fn real_root_id(&self) -> BackendResult<String> {
        if self.root_id == "root" {
            Ok(self.get_file("root", "the root folder").await?.id)
        } else {
            Ok(self.root_id.clone())
        }
    }

    fn entry(&self, file: &DriveFile, rel: &str) -> FileEntry {
        let folder = file.is_folder();
        FileEntry {
            path: rel.to_owned(),
            name: if rel.is_empty() { file.name.clone() } else { file_name_of(rel).to_owned() },
            kind: if folder { FileKind::Dir } else { FileKind::File },
            size: if folder { None } else { file.size.as_deref().and_then(|s| s.parse().ok()) },
            modified: parse_ts(file.modified_time.as_deref()),
            mime: (!folder && !file.mime_type.is_empty()).then(|| file.mime_type.clone()),
        }
    }

    // ---------------------------------------------------------------------------------------
    // Operations
    // ---------------------------------------------------------------------------------------

    pub async fn test_connection(&self) -> BackendResult<ConnectionReport> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct User {
            email_address: Option<String>,
        }
        #[derive(Deserialize)]
        struct Quota {
            limit: Option<String>,
            usage: Option<String>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct About {
            user: Option<User>,
            storage_quota: Option<Quota>,
        }
        let started = Instant::now();
        let url = self.api("/about");
        let resp = self
            .send(|t| {
                self.client
                    .get(&url)
                    .bearer_auth(t)
                    .query(&[("fields", "user(emailAddress),storageQuota(limit,usage)")])
            })
            .await?;
        let about: About = self.json(resp, "the account").await?;
        let root = self.resolve("").await?.ok_or_else(|| BackendError::NotFound("the root folder".into()))?;
        let mut details = Vec::new();
        if let Some(email) = about.user.and_then(|u| u.email_address) {
            details.push(format!("Account: {email}"));
        }
        details.push(format!("Cartella radice: {}", root.file.name));
        if let Some(q) = about.storage_quota {
            let limit = q.limit.and_then(|l| l.parse::<u64>().ok());
            let usage = q.usage.and_then(|u| u.parse::<u64>().ok());
            match (limit, usage) {
                (Some(l), Some(u)) => {
                    details.push(format!("Spazio libero: {}", names::human_size(l.saturating_sub(u))))
                }
                (None, Some(u)) => details.push(format!("Spazio usato: {}", names::human_size(u))),
                _ => {}
            }
        }
        Ok(ConnectionReport {
            message: "Google Drive raggiungibile".into(),
            latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            details,
        })
    }

    pub async fn list(&self, path: &str) -> BackendResult<Vec<FileEntry>> {
        let rel = normalize_rel_path(path)?;
        let dir = self.resolve(&rel).await?.ok_or_else(|| BackendError::NotFound(rel.clone()))?;
        if !dir.file.is_folder() {
            return Err(BackendError::InvalidInput(format!("{rel} is not a directory")));
        }
        let q = format!("'{}' in parents and trashed = false", q_escape(&dir.file.id));
        let mut out = Vec::new();
        let mut page_token: Option<String> = None;
        loop {
            let page = self.list_page(&q, page_token.as_deref(), 1000, None).await?;
            for file in &page.files {
                if names::is_addressable_name(&file.name) {
                    out.push(self.entry(file, &join_rel_path(&rel, &file.name)));
                }
            }
            match page.next_page_token {
                Some(t) if out.len() < LIST_MAX_ENTRIES => page_token = Some(t),
                _ => break,
            }
        }
        out.truncate(LIST_MAX_ENTRIES);
        names::sort_entries(&mut out);
        Ok(out)
    }

    pub async fn stat(&self, path: &str) -> BackendResult<Option<FileEntry>> {
        let rel = normalize_rel_path(path)?;
        Ok(self.resolve(&rel).await?.map(|r| self.entry(&r.file, &rel)))
    }

    pub async fn read(&self, path: &str, max_bytes: u64) -> BackendResult<FileBytes> {
        let rel = normalize_rel_path(path)?;
        let file = self.resolve(&rel).await?.ok_or_else(|| BackendError::NotFound(rel.clone()))?.file;
        if file.is_folder() {
            return Err(BackendError::InvalidInput(format!("{rel} is a directory")));
        }
        let mut entry = self.entry(&file, &rel);
        let cap = max_bytes.min(http::MAX_BODY_BYTES);
        let resp = if file.is_google_native() {
            let export = export_mime(&file.mime_type).ok_or_else(|| {
                BackendError::Unsupported(format!(
                    "{rel} is a Google file type that cannot be exported ({})",
                    file.mime_type
                ))
            })?;
            entry.mime = Some(if file.mime_type == "application/vnd.google-apps.spreadsheet" {
                SHEET_EXPORT_MIME.to_owned()
            } else {
                export.to_owned()
            });
            let url = self.api(&format!("/files/{}/export", file.id));
            self.send(|t| {
                self.client.get(&url).bearer_auth(t).query(&[("mimeType", export)]).timeout(http::transfer_timeout(cap))
            })
            .await?
        } else {
            let url = self.api(&format!("/files/{}", file.id));
            let size = entry.size;
            self.send(|t| {
                let mut req = self
                    .client
                    .get(&url)
                    .bearer_auth(t)
                    .query(&[("alt", "media"), ("supportsAllDrives", "true")])
                    .timeout(http::transfer_timeout(cap));
                if cap > 0 && size.is_some_and(|s| s > cap) {
                    req = req.header(RANGE, format!("bytes=0-{}", cap - 1));
                }
                req
            })
            .await?
        };
        let status = resp.status();
        if status == StatusCode::RANGE_NOT_SATISFIABLE {
            return Ok(FileBytes { entry, data: Vec::new(), truncated: false });
        }
        if !(status == StatusCode::OK || status == StatusCode::PARTIAL_CONTENT) {
            return Err(api_error(resp, &rel).await);
        }
        let (data, more) = read_capped(resp, cap).await?;
        let truncated = more || entry.size.is_some_and(|s| s > data.len() as u64);
        if file.is_google_native() && !truncated {
            entry.size = Some(data.len() as u64);
        }
        Ok(FileBytes { entry, data, truncated })
    }

    pub async fn write(&self, path: &str, data: &[u8], options: &WriteOptions) -> BackendResult<FileEntry> {
        self.ensure_writable()?;
        let rel = normalize_rel_path(path)?;
        if rel.is_empty() {
            return Err(BackendError::InvalidInput("a file name is required".into()));
        }
        let name = file_name_of(&rel).to_owned();
        let parent = self.resolve_dir(parent_rel_path(&rel), options.create_parents).await.map_err(|e| match e {
            BackendError::NotFound(_) => BackendError::NotFound(format!("the parent folder of {rel} does not exist")),
            other => other,
        })?;
        let existing = pick(self.children_named(&parent.id, &name).await?, &name, false);
        let mime = names::guess_mime(&name).unwrap_or_else(|| "application/octet-stream".into());
        let file = match existing {
            Some(f) if f.is_folder() => {
                return Err(BackendError::AlreadyExists(format!("{rel} is an existing folder")));
            }
            Some(_) if !options.overwrite => return Err(BackendError::AlreadyExists(rel)),
            Some(f) if f.is_google_native() => {
                return Err(BackendError::Unsupported(format!("{rel} is a Google document and cannot be overwritten")));
            }
            Some(f) => self.upload(Some(&f.id), None, &name, data, &mime).await?,
            None => self.upload(None, Some(&parent.id), &name, data, &mime).await?,
        };
        Ok(self.entry(&file, &rel))
    }

    /// Creates (`existing = None`) or updates the content of a file.
    async fn upload(
        &self,
        existing: Option<&str>,
        parent: Option<&str>,
        name: &str,
        data: &[u8],
        mime: &str,
    ) -> BackendResult<DriveFile> {
        let metadata = match existing {
            Some(_) => json!({}),
            None => json!({ "name": name, "parents": [parent.unwrap_or("root")] }),
        };
        let url = match existing {
            Some(id) => format!("{}/files/{id}", self.ep.upload_base),
            None => format!("{}/files", self.ep.upload_base),
        };
        let timeout = http::transfer_timeout(data.len() as u64);
        let what = file_name_of(name);
        if data.len() <= MULTIPART_LIMIT {
            let boundary = format!("flusso-{}", http::random_hex::<16>()?);
            let mut body = Vec::with_capacity(data.len() + 512);
            body.extend_from_slice(
                format!("--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n").as_bytes(),
            );
            body.extend_from_slice(metadata.to_string().as_bytes());
            body.extend_from_slice(format!("\r\n--{boundary}\r\nContent-Type: {mime}\r\n\r\n").as_bytes());
            body.extend_from_slice(data);
            body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
            let content_type = format!("multipart/related; boundary={boundary}");
            let resp = self
                .send(|t| {
                    let req = if existing.is_some() { self.client.patch(&url) } else { self.client.post(&url) };
                    req.bearer_auth(t)
                        .query(&[("uploadType", "multipart"), ("supportsAllDrives", "true"), ("fields", FILE_FIELDS)])
                        .header(CONTENT_TYPE, content_type.as_str())
                        .timeout(timeout)
                        .body(body.clone())
                })
                .await?;
            return self.json(resp, what).await;
        }
        // Resumable session: one request for the metadata, then the whole content in one PUT.
        let len = data.len().to_string();
        let resp = self
            .send(|t| {
                let req = if existing.is_some() { self.client.patch(&url) } else { self.client.post(&url) };
                req.bearer_auth(t)
                    .query(&[("uploadType", "resumable"), ("supportsAllDrives", "true"), ("fields", FILE_FIELDS)])
                    .header("X-Upload-Content-Type", mime)
                    .header("X-Upload-Content-Length", len.as_str())
                    .json(&metadata)
            })
            .await?;
        if !resp.status().is_success() {
            return Err(api_error(resp, what).await);
        }
        let session = resp
            .headers()
            .get(LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
            .ok_or_else(|| BackendError::Protocol("Drive did not return an upload session".into()))?;
        let resp = self
            .send(|t| {
                self.client.put(&session).bearer_auth(t).header(CONTENT_TYPE, mime).timeout(timeout).body(data.to_vec())
            })
            .await?;
        self.json(resp, what).await
    }

    async fn create_folder(&self, parent_id: &str, name: &str) -> BackendResult<DriveFile> {
        let url = self.api("/files");
        let body = json!({ "name": name, "mimeType": FOLDER_MIME, "parents": [parent_id] });
        let resp = self
            .send(|t| {
                self.client
                    .post(&url)
                    .bearer_auth(t)
                    .query(&[("supportsAllDrives", "true"), ("fields", FILE_FIELDS)])
                    .json(&body)
            })
            .await?;
        self.json(resp, name).await
    }

    /// Creates every missing folder of `rel` and returns the last one.
    async fn mkdir_p(&self, rel: &str) -> BackendResult<DriveFile> {
        let mut current = self.resolve("").await?.ok_or_else(|| BackendError::NotFound("the root folder".into()))?.file;
        let mut walked = String::new();
        for seg in rel.split('/').filter(|s| !s.is_empty()) {
            walked = join_rel_path(&walked, seg);
            current = match pick(self.children_named(&current.id, seg).await?, seg, true) {
                Some(f) if f.is_folder() => f,
                Some(_) => return Err(BackendError::AlreadyExists(format!("{walked} is a file, not a folder"))),
                None => self.create_folder(&current.id, seg).await?,
            };
        }
        Ok(current)
    }

    pub async fn mkdir(&self, path: &str, parents: bool) -> BackendResult<FileEntry> {
        self.ensure_writable()?;
        let rel = normalize_rel_path(path)?;
        if rel.is_empty() {
            return Err(BackendError::InvalidInput("a directory name is required".into()));
        }
        if let Some(existing) = self.resolve(&rel).await? {
            return if existing.file.is_folder() && parents {
                Ok(self.entry(&existing.file, &rel))
            } else {
                Err(BackendError::AlreadyExists(rel))
            };
        }
        let folder = if parents {
            self.mkdir_p(&rel).await?
        } else {
            let parent = self.resolve_dir(parent_rel_path(&rel), false).await.map_err(|e| match e {
                BackendError::NotFound(_) => {
                    BackendError::NotFound(format!("the parent folder of {rel} does not exist"))
                }
                other => other,
            })?;
            self.create_folder(&parent.id, file_name_of(&rel)).await?
        };
        Ok(self.entry(&folder, &rel))
    }

    pub async fn rename(&self, from: &str, to: &str, overwrite: bool) -> BackendResult<FileEntry> {
        self.ensure_writable()?;
        let from = normalize_rel_path(from)?;
        let to = normalize_rel_path(to)?;
        if from.is_empty() || to.is_empty() {
            return Err(BackendError::InvalidInput("the folder root cannot be moved or replaced".into()));
        }
        if from == to {
            return Err(BackendError::InvalidInput("source and destination are the same".into()));
        }
        if to.starts_with(&format!("{from}/")) {
            return Err(BackendError::InvalidInput("a directory cannot be moved inside itself".into()));
        }
        let src = self.resolve(&from).await?.ok_or_else(|| BackendError::NotFound(from.clone()))?;
        let dest_parent = self.resolve_dir(parent_rel_path(&to), false).await.map_err(|e| match e {
            BackendError::NotFound(_) => BackendError::NotFound(format!("the parent folder of {to} does not exist")),
            other => other,
        })?;
        let new_name = file_name_of(&to).to_owned();
        let mut replaced = None;
        if let Some(dest) = pick(self.children_named(&dest_parent.id, &new_name).await?, &new_name, false)
            && dest.id != src.file.id
        {
            if !overwrite {
                return Err(BackendError::AlreadyExists(to));
            }
            if dest.is_folder() || src.file.is_folder() {
                return Err(BackendError::AlreadyExists(format!("{to} exists and folders are never overwritten")));
            }
            // Trashed only after the move succeeded: a failed move leaves the destination alone.
            replaced = Some(dest.id);
        }
        let old_parent = match src.parent_id.as_deref() {
            Some(p) if p == self.root_id && p == "root" => self.real_root_id().await?,
            Some(p) => p.to_owned(),
            None => return Err(BackendError::InvalidInput("the folder root cannot be moved".into())),
        };
        let url = self.api(&format!("/files/{}", src.file.id));
        let body = json!({ "name": new_name });
        let moving = old_parent != dest_parent.id;
        let resp = self
            .send(|t| {
                let mut req = self
                    .client
                    .patch(&url)
                    .bearer_auth(t)
                    .query(&[("supportsAllDrives", "true"), ("fields", FILE_FIELDS)])
                    .json(&body);
                if moving {
                    req = req.query(&[("addParents", dest_parent.id.as_str()), ("removeParents", old_parent.as_str())]);
                }
                req
            })
            .await?;
        let file: DriveFile = self.json(resp, &from).await?;
        if let Some(old) = replaced
            && let Err(e) = self.trash(&old, &to).await
        {
            return Err(BackendError::Other(format!(
                "{from} was moved to {to}, but the file that was there could not be moved to the trash ({e}): \
                 the folder now holds two files with that name"
            )));
        }
        Ok(self.entry(&file, &to))
    }

    async fn trash(&self, id: &str, what: &str) -> BackendResult<()> {
        let url = self.api(&format!("/files/{id}"));
        let body = json!({ "trashed": true });
        let resp = self
            .send(|t| {
                self.client
                    .patch(&url)
                    .bearer_auth(t)
                    .query(&[("supportsAllDrives", "true"), ("fields", "id")])
                    .json(&body)
            })
            .await?;
        let _: serde_json::Value = self.json(resp, what).await?;
        Ok(())
    }

    /// Moves to the Drive trash (recoverable for 30 days), never deletes permanently.
    pub async fn delete(&self, path: &str, recursive: bool) -> BackendResult<()> {
        self.ensure_writable()?;
        let rel = normalize_rel_path(path)?;
        if rel.is_empty() {
            return Err(BackendError::InvalidInput("the folder root cannot be deleted".into()));
        }
        let file = self.resolve(&rel).await?.ok_or_else(|| BackendError::NotFound(rel.clone()))?.file;
        if file.is_folder() && !recursive && self.has_children(&file.id).await? {
            return Err(BackendError::InvalidInput(format!(
                "{rel} is not empty: pass recursive to delete it with its content"
            )));
        }
        self.trash(&file.id, &rel).await
    }

    /// Server-side search (`name contains`, plus `fullText contains` when `content` is set),
    /// restricted to the subtree of `query.path` by walking each hit's parents.
    pub async fn search(&self, query: &FileSearchQuery) -> BackendResult<Vec<FileSearchHit>> {
        let matcher = NameMatcher::new(&query.query)?;
        let start_rel = normalize_rel_path(&query.path)?;
        let start = self.resolve_dir(&start_rel, false).await?;
        let hint = q_escape(matcher.literal_hint());
        let full_text = query.content && !matcher.is_glob();
        let cap = names::result_cap(query.max_results);
        if !full_text {
            // Drive's `name contains` matches word prefixes only ("port" never finds
            // "Report.docx") and runs over the whole Drive: walk the subtree instead, matching
            // names locally like the other backends.
            return self.search_tree(&matcher, &start.id, &start_rel, cap).await;
        }
        let q = format!("(name contains '{hint}' or fullText contains '{hint}') and trashed = false");
        let corpora = start.drive_id.as_deref().map(|d| ("drive", d));
        let deadline = Instant::now() + SEARCH_TIME_BUDGET;
        let mut cache: HashMap<String, Option<(String, Option<String>)>> = HashMap::new();
        let mut lookups = 0usize;
        let mut examined = 0usize;
        let mut hits = Vec::new();
        let mut page_token: Option<String> = None;
        'pages: loop {
            let page = self.list_page(&q, page_token.as_deref(), 200, corpora).await?;
            for file in &page.files {
                examined += 1;
                if examined > SEARCH_MAX_CANDIDATES || Instant::now() > deadline {
                    break 'pages;
                }
                let name_hit = matcher.matches(&file.name);
                if !name_hit && !full_text {
                    continue;
                }
                let Some(sub) = self.path_under(file, &start.id, &mut cache, &mut lookups).await else { continue };
                hits.push(FileSearchHit {
                    entry: self.entry(file, &join_rel_path(&start_rel, &sub)),
                    line: None,
                    snippet: None,
                });
                if hits.len() >= cap {
                    break 'pages;
                }
            }
            match page.next_page_token {
                Some(t) => page_token = Some(t),
                None => break,
            }
        }
        Ok(hits)
    }

    /// Name search by listing the subtree breadth first (bounded by [`SEARCH_MAX_FOLDERS`] and
    /// [`SEARCH_TIME_BUDGET`]).
    async fn search_tree(
        &self,
        matcher: &NameMatcher,
        start_id: &str,
        start_rel: &str,
        cap: usize,
    ) -> BackendResult<Vec<FileSearchHit>> {
        let deadline = Instant::now() + SEARCH_TIME_BUDGET;
        let mut queue: VecDeque<(String, String)> = VecDeque::from([(start_id.to_owned(), start_rel.to_owned())]);
        let mut listed = 0usize;
        let mut hits = Vec::new();
        while let Some((id, rel)) = queue.pop_front() {
            listed += 1;
            if listed > SEARCH_MAX_FOLDERS || Instant::now() > deadline {
                tracing::info!(folders = listed - 1, "Drive name search stopped at its budget: results may be partial");
                break;
            }
            let q = format!("'{}' in parents and trashed = false", q_escape(&id));
            let mut page_token: Option<String> = None;
            loop {
                let page = self.list_page(&q, page_token.as_deref(), 1000, None).await?;
                for file in &page.files {
                    if !names::is_addressable_name(&file.name) {
                        continue;
                    }
                    let path = join_rel_path(&rel, &file.name);
                    if file.is_folder() {
                        queue.push_back((file.id.clone(), path.clone()));
                    }
                    if matcher.matches(&file.name) {
                        hits.push(FileSearchHit { entry: self.entry(file, &path), line: None, snippet: None });
                        if hits.len() >= cap {
                            return Ok(hits);
                        }
                    }
                }
                match page.next_page_token {
                    Some(t) => page_token = Some(t),
                    None => break,
                }
            }
        }
        Ok(hits)
    }

    /// Path of `file` relative to the folder `ancestor_id`, `None` if it is not inside it.
    async fn path_under(
        &self,
        file: &DriveFile,
        ancestor_id: &str,
        cache: &mut HashMap<String, Option<(String, Option<String>)>>,
        lookups: &mut usize,
    ) -> Option<String> {
        if !names::is_addressable_name(&file.name) || file.id == ancestor_id {
            return None;
        }
        let mut segments = vec![file.name.clone()];
        let mut current = file.parents.first().cloned();
        for _ in 0..SEARCH_MAX_DEPTH {
            let id = current?;
            if id == ancestor_id {
                segments.reverse();
                return Some(segments.join("/"));
            }
            if !cache.contains_key(&id) {
                if *lookups >= SEARCH_MAX_LOOKUPS {
                    return None;
                }
                *lookups += 1;
                let info =
                    self.get_file(&id, "a parent folder").await.ok().map(|f| (f.name, f.parents.into_iter().next()));
                cache.insert(id.clone(), info);
            }
            let (name, parent) = cache.get(&id)?.clone()?;
            if !names::is_addressable_name(&name) {
                return None;
            }
            segments.push(name);
            current = parent;
        }
        None
    }
}

/// Maps a Drive API error answer.
async fn api_error(resp: Response, what: &str) -> BackendError {
    let status = resp.status();
    let body = http::error_text(resp).await;
    let parsed: Option<ApiErrorBody> = serde_json::from_str(&body).ok();
    let (message, reason) = match &parsed {
        Some(b) => (b.error.message.clone(), b.error.errors.first().map(|e| e.reason.clone()).unwrap_or_default()),
        None => (String::new(), String::new()),
    };
    match (status.as_u16(), reason.as_str()) {
        (401, _) => BackendError::AuthFailed("Google rejected the access token: connect the account again".into()),
        (_, "storageQuotaExceeded" | "quotaExceeded") => BackendError::TooLarge("Google Drive storage is full".into()),
        (_, "exportSizeLimitExceeded") => BackendError::TooLarge(format!("{what} is too large to be exported")),
        (_, "rateLimitExceeded" | "userRateLimitExceeded" | "sharingRateLimitExceeded") => {
            BackendError::Network("Google Drive rate limit reached, retry later".into())
        }
        (403, _) => BackendError::PermissionDenied(if message.is_empty() { what.to_owned() } else { message }),
        (404, _) => BackendError::NotFound(what.to_owned()),
        (400, _) => {
            BackendError::InvalidInput(if message.is_empty() { format!("bad request for {what}") } else { message })
        }
        _ => http::status_error(status, what, (!message.is_empty()).then_some(message.as_str())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(id: &str, name: &str, mime: &str, created: &str) -> DriveFile {
        DriveFile {
            id: id.into(),
            name: name.into(),
            mime_type: mime.into(),
            size: None,
            modified_time: None,
            created_time: Some(created.into()),
            parents: vec![],
            drive_id: None,
        }
    }

    #[test]
    fn deterministic_pick() {
        let a = file("b", "Doc", "text/plain", "2026-01-02T00:00:00Z");
        let b = file("a", "Doc", "text/plain", "2026-01-01T00:00:00Z");
        let c = file("c", "Doc", FOLDER_MIME, "2026-03-01T00:00:00Z");
        assert_eq!(pick(vec![a.clone(), b.clone(), c.clone()], "Doc", false).unwrap().id, "a");
        assert_eq!(pick(vec![a.clone(), b.clone(), c.clone()], "Doc", true).unwrap().id, "c");
        // exact-case match preferred over a case-insensitive server match
        let lower = file("d", "doc", "text/plain", "2025-01-01T00:00:00Z");
        assert_eq!(pick(vec![lower, a], "Doc", false).unwrap().id, "b");
        assert!(pick(vec![], "x", false).is_none());
    }

    #[test]
    fn helpers() {
        assert_eq!(q_escape(r"l'arte\x"), r"l\'arte\\x");
        assert_eq!(export_mime("application/vnd.google-apps.spreadsheet"), Some("text/csv"));
        assert_eq!(export_mime("application/vnd.google-apps.form"), None);
        assert!(file("x", "y", "application/vnd.google-apps.document", "").is_google_native());
        assert!(!file("x", "y", FOLDER_MIME, "").is_google_native());
    }
}
