//! WebDAV backend (Nextcloud, ownCloud and generic WebDAV servers).
//!
//! The configured `base_url` may be either the server address (`https://cloud.example.com`,
//! also with a sub-path such as `/nextcloud`) or the full DAV endpoint
//! (`https://cloud.example.com/remote.php/dav/files/mario`). If the URL path already contains
//! `remote.php` or a `dav`/`webdav` segment it is used as is; otherwise the Nextcloud files
//! endpoint `/remote.php/dav/files/<username>` is appended. `root_path` is then appended.
//!
//! Every path segment is percent-encoded; `href`s returned by the server are decoded and made
//! relative to the root. Redirects are not followed (they would turn PROPFIND/MOVE into GET):
//! a redirect is reported so the user can fix the address.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use flusso_core::backend::{
    ConnectionReport, FileBytes, FileEntry, FileKind, FileSearchHit, FileSearchQuery, WriteOptions, file_name_of,
    join_rel_path, normalize_rel_path, parent_rel_path,
};
use flusso_core::models::WebdavConfig;
use flusso_core::{BackendError, BackendResult, Timestamp};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use quick_xml::events::Event;
use quick_xml::name::{Namespace, ResolveResult};
use reqwest::header::{CONTENT_TYPE, HeaderValue, LOCATION, RANGE};
use reqwest::{Client, Method, RequestBuilder, Response, StatusCode};
use url::Url;

use crate::http::{self, map_reqwest, read_capped, status_error};
use crate::names::{self, NameMatcher};

/// Characters left unencoded in a path segment: RFC 3986 "unreserved".
const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');

/// Directories a name search may list.
const SEARCH_MAX_DIRS: usize = 300;
/// Time budget of a name search.
const SEARCH_TIME_BUDGET: Duration = Duration::from_secs(20);

const PROPFIND_BODY: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/><d:getcontentlength/><d:getlastmodified/><d:getcontenttype/></d:prop></d:propfind>"#;

const PROPFIND_QUOTA_BODY: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/><d:getlastmodified/><d:quota-available-bytes/><d:quota-used-bytes/></d:prop></d:propfind>"#;

/// One `<d:response>` of a multistatus answer (only properties from 2xx propstats).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DavItem {
    pub href: String,
    pub is_dir: bool,
    pub size: Option<u64>,
    pub modified: Option<Timestamp>,
    pub mime: Option<String>,
    pub quota_available: Option<i64>,
    pub quota_used: Option<i64>,
}

/// A WebDAV folder bound to one request context.
pub struct Dav<'a> {
    client: &'a Client,
    /// Root URL (endpoint + root path), already encoded, no trailing slash.
    root_url: String,
    /// Decoded path of `root_url`, no trailing slash.
    root_path_decoded: String,
    host: String,
    username: &'a str,
    password: &'a str,
    writable: bool,
}

impl<'a> Dav<'a> {
    pub fn new(
        client: &'a Client,
        cfg: &'a WebdavConfig,
        secret: Option<&'a str>,
        writable: bool,
    ) -> BackendResult<Self> {
        let password = secret
            .filter(|s| !s.is_empty())
            .ok_or_else(|| BackendError::Secret("no password stored for this folder".into()))?;
        let username = cfg.username.trim();
        if username.is_empty() {
            return Err(BackendError::InvalidInput("the WebDAV username is empty".into()));
        }
        let endpoint = dav_endpoint(&cfg.base_url, username)?;
        let root = normalize_rel_path(cfg.root_path.trim().trim_start_matches(['/', '\\']))?;
        let mut root_url = endpoint.as_str().trim_end_matches('/').to_owned();
        if !root.is_empty() {
            root_url.push('/');
            root_url.push_str(&encode_rel(&root));
        }
        let parsed =
            Url::parse(&root_url).map_err(|e| BackendError::InvalidInput(format!("invalid WebDAV URL: {e}")))?;
        let root_path_decoded = decode_path(parsed.path()).trim_end_matches('/').to_owned();
        let host = parsed.host_str().unwrap_or_default().to_owned();
        Ok(Self { client, root_url, root_path_decoded, host, username, password, writable })
    }

    fn url_for(&self, rel: &str, dir: bool) -> String {
        let mut url = self.root_url.clone();
        url.push('/');
        if !rel.is_empty() {
            url.push_str(&encode_rel(rel));
            if dir {
                url.push('/');
            }
        }
        url
    }

    fn request(&self, method: Method, url: &str) -> RequestBuilder {
        self.client.request(method, url).basic_auth(self.username, Some(self.password))
    }

    fn ensure_writable(&self) -> BackendResult<()> {
        if self.writable { Ok(()) } else { Err(BackendError::ReadOnly("this folder is read only".into())) }
    }

    /// Decoded `href` -> path relative to the root (`None` if outside it).
    fn href_to_rel(&self, href: &str) -> Option<String> {
        let path = if href.starts_with("http://") || href.starts_with("https://") {
            Url::parse(href).ok()?.path().to_owned()
        } else {
            href.to_owned()
        };
        let decoded = decode_path(&path);
        let decoded = decoded.trim_end_matches('/');
        let rest = decoded.strip_prefix(&self.root_path_decoded)?;
        if !rest.is_empty() && !rest.starts_with('/') {
            return None;
        }
        normalize_rel_path(rest.trim_start_matches('/')).ok()
    }

    fn entry_of(&self, item: &DavItem, rel: &str) -> FileEntry {
        let name = if rel.is_empty() {
            self.root_path_decoded.rsplit('/').next().unwrap_or_default().to_owned()
        } else {
            file_name_of(rel).to_owned()
        };
        FileEntry {
            path: rel.to_owned(),
            mime: if item.is_dir { None } else { item.mime.clone().or_else(|| names::guess_mime(&name)) },
            name,
            kind: if item.is_dir { FileKind::Dir } else { FileKind::File },
            size: if item.is_dir { None } else { item.size },
            modified: item.modified,
        }
    }

    async fn propfind(&self, url: &str, depth: &str, body: &'static str, what: &str) -> BackendResult<Vec<DavItem>> {
        let method = dav_method(b"PROPFIND")?;
        let resp = self
            .request(method, url)
            .header("Depth", depth)
            .header(CONTENT_TYPE, "application/xml; charset=utf-8")
            .body(body)
            .send()
            .await
            .map_err(map_reqwest)?;
        if resp.status() != StatusCode::MULTI_STATUS {
            return Err(self.error_for(resp, what).await);
        }
        let (data, truncated) = read_capped(resp, http::MAX_BODY_BYTES).await?;
        if truncated {
            return Err(BackendError::TooLarge(format!("the listing of {what} is too large")));
        }
        let xml = String::from_utf8_lossy(&data);
        parse_multistatus(&xml)
    }

    async fn error_for(&self, resp: Response, what: &str) -> BackendError {
        let status = resp.status();
        if status.is_redirection() {
            let target = resp.headers().get(LOCATION).and_then(|v| v.to_str().ok()).unwrap_or("?").to_owned();
            return BackendError::InvalidInput(format!(
                "the server redirected the request to {target}: update the server address"
            ));
        }
        let detail = sabre_message(&http::error_text(resp).await);
        status_error(status, what, detail.as_deref())
    }

    /// `None` when the path does not exist.
    async fn stat_item(&self, rel: &str) -> BackendResult<Option<DavItem>> {
        match self.propfind(&self.url_for(rel, false), "0", PROPFIND_BODY, display(rel)).await {
            Ok(items) => Ok(items.into_iter().next()),
            Err(BackendError::NotFound(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub async fn test_connection(&self) -> BackendResult<ConnectionReport> {
        let started = Instant::now();
        let items = self.propfind(&self.url_for("", true), "0", PROPFIND_QUOTA_BODY, "the folder root").await?;
        let root = items.into_iter().next().ok_or_else(|| BackendError::Protocol("empty PROPFIND answer".into()))?;
        if !root.is_dir {
            return Err(BackendError::InvalidInput("the configured root is not a folder".into()));
        }
        let mut details = vec![format!("Server: {}", self.host), format!("Percorso: {}", self.root_path_or_slash())];
        if let Some(free) = root.quota_available.filter(|q| *q >= 0) {
            details.push(format!("Spazio libero: {}", names::human_size(free.unsigned_abs())));
        }
        if let Some(used) = root.quota_used.filter(|q| *q >= 0) {
            details.push(format!("Spazio usato: {}", names::human_size(used.unsigned_abs())));
        }
        Ok(ConnectionReport {
            message: "Connessione WebDAV riuscita".into(),
            latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            details,
        })
    }

    fn root_path_or_slash(&self) -> &str {
        if self.root_path_decoded.is_empty() { "/" } else { &self.root_path_decoded }
    }

    pub async fn list(&self, path: &str) -> BackendResult<Vec<FileEntry>> {
        let rel = normalize_rel_path(path)?;
        let items = self.propfind(&self.url_for(&rel, true), "1", PROPFIND_BODY, display(&rel)).await?;
        let mut out = Vec::new();
        let mut saw_self = false;
        for item in &items {
            let Some(item_rel) = self.href_to_rel(&item.href) else {
                tracing::debug!("ignoring href outside the root: {}", item.href);
                continue;
            };
            if item_rel == rel {
                saw_self = true;
                if !item.is_dir {
                    return Err(BackendError::InvalidInput(format!("{} is not a directory", display(&rel))));
                }
                continue;
            }
            if parent_rel_path(&item_rel) != rel || !names::is_addressable_name(file_name_of(&item_rel)) {
                continue;
            }
            out.push(self.entry_of(item, &item_rel));
        }
        if !saw_self && items.is_empty() {
            return Err(BackendError::NotFound(display(&rel).to_owned()));
        }
        names::sort_entries(&mut out);
        Ok(out)
    }

    pub async fn stat(&self, path: &str) -> BackendResult<Option<FileEntry>> {
        let rel = normalize_rel_path(path)?;
        Ok(self.stat_item(&rel).await?.map(|item| self.entry_of(&item, &rel)))
    }

    pub async fn read(&self, path: &str, max_bytes: u64) -> BackendResult<FileBytes> {
        let rel = normalize_rel_path(path)?;
        let item = self.stat_item(&rel).await?.ok_or_else(|| BackendError::NotFound(display(&rel).to_owned()))?;
        if item.is_dir {
            return Err(BackendError::InvalidInput(format!("{} is a directory", display(&rel))));
        }
        let entry = self.entry_of(&item, &rel);
        let cap = max_bytes.min(http::MAX_BODY_BYTES);
        let mut req = self.request(Method::GET, &self.url_for(&rel, false)).timeout(http::transfer_timeout(cap));
        if cap > 0 && item.size.is_none_or(|s| s > cap) {
            req = req.header(RANGE, format!("bytes=0-{}", cap - 1));
        }
        let resp = req.send().await.map_err(map_reqwest)?;
        let status = resp.status();
        if !(status == StatusCode::OK || status == StatusCode::PARTIAL_CONTENT) {
            if status == StatusCode::RANGE_NOT_SATISFIABLE {
                // Empty file asked with a range.
                return Ok(FileBytes { entry, data: Vec::new(), truncated: false });
            }
            return Err(self.error_for(resp, display(&rel)).await);
        }
        let (data, more) = read_capped(resp, cap).await?;
        let truncated = more || item.size.is_some_and(|s| s > data.len() as u64);
        Ok(FileBytes { entry, data, truncated })
    }

    pub async fn write(&self, path: &str, data: &[u8], options: &WriteOptions) -> BackendResult<FileEntry> {
        self.ensure_writable()?;
        let rel = normalize_rel_path(path)?;
        if rel.is_empty() {
            return Err(BackendError::InvalidInput("a file name is required".into()));
        }
        match self.stat_item(&rel).await? {
            Some(item) if item.is_dir => {
                return Err(BackendError::AlreadyExists(format!("{rel} is an existing directory")));
            }
            Some(_) if !options.overwrite => return Err(BackendError::AlreadyExists(rel)),
            _ => {}
        }
        let parent = parent_rel_path(&rel).to_owned();
        if options.create_parents && !parent.is_empty() {
            self.ensure_dirs(&parent).await?;
        }
        let mime = names::guess_mime(&rel).unwrap_or_else(|| "application/octet-stream".into());
        let mut req = self
            .request(Method::PUT, &self.url_for(&rel, false))
            .header(CONTENT_TYPE, mime)
            .timeout(http::transfer_timeout(data.len() as u64))
            .body(data.to_vec());
        if !options.overwrite {
            req = req.header("If-None-Match", HeaderValue::from_static("*"));
        }
        let resp = req.send().await.map_err(map_reqwest)?;
        match resp.status() {
            StatusCode::OK | StatusCode::CREATED | StatusCode::NO_CONTENT => {}
            StatusCode::PRECONDITION_FAILED => return Err(BackendError::AlreadyExists(rel)),
            _ => return Err(self.error_for(resp, &rel).await),
        }
        Ok(match self.stat_item(&rel).await? {
            Some(item) => self.entry_of(&item, &rel),
            None => FileEntry {
                name: file_name_of(&rel).to_owned(),
                mime: names::guess_mime(&rel),
                path: rel,
                kind: FileKind::File,
                size: Some(data.len() as u64),
                modified: Some(flusso_core::now()),
            },
        })
    }

    /// `mkdir -p`: creates every missing directory of `rel`.
    async fn ensure_dirs(&self, rel: &str) -> BackendResult<()> {
        let mut current = String::new();
        for seg in rel.split('/') {
            current = join_rel_path(&current, seg);
            match self.stat_item(&current).await? {
                Some(item) if item.is_dir => continue,
                Some(_) => return Err(BackendError::AlreadyExists(format!("{current} is a file, not a directory"))),
                None => self.mkcol(&current).await?,
            }
        }
        Ok(())
    }

    async fn mkcol(&self, rel: &str) -> BackendResult<()> {
        let resp = self.request(dav_method(b"MKCOL")?, &self.url_for(rel, true)).send().await.map_err(map_reqwest)?;
        match resp.status() {
            StatusCode::CREATED | StatusCode::OK | StatusCode::NO_CONTENT => Ok(()),
            StatusCode::METHOD_NOT_ALLOWED => Err(BackendError::AlreadyExists(rel.to_owned())),
            _ => Err(self.error_for(resp, rel).await),
        }
    }

    pub async fn mkdir(&self, path: &str, parents: bool) -> BackendResult<FileEntry> {
        self.ensure_writable()?;
        let rel = normalize_rel_path(path)?;
        if rel.is_empty() {
            return Err(BackendError::InvalidInput("a directory name is required".into()));
        }
        match self.stat_item(&rel).await? {
            Some(item) if item.is_dir && parents => return Ok(self.entry_of(&item, &rel)),
            Some(_) => return Err(BackendError::AlreadyExists(rel)),
            None => {}
        }
        if parents {
            self.ensure_dirs(&rel).await?;
        } else {
            self.mkcol(&rel).await?;
        }
        Ok(match self.stat_item(&rel).await? {
            Some(item) => self.entry_of(&item, &rel),
            None => FileEntry {
                name: file_name_of(&rel).to_owned(),
                path: rel,
                kind: FileKind::Dir,
                size: None,
                modified: None,
                mime: None,
            },
        })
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
        let src = self.stat_item(&from).await?.ok_or_else(|| BackendError::NotFound(from.clone()))?;
        // A case-only rename on a case-insensitive server finds the source itself at `to`: that
        // is not an existing destination. On a case-sensitive server (Nextcloud) `to` can be a
        // different item ("reports" file vs "Reports" folder) and gets the normal checks.
        let case_only = from.to_lowercase() == to.to_lowercase();
        let same_href = |a: &DavItem, b: &DavItem| a.href.trim_end_matches('/') == b.href.trim_end_matches('/');
        if let Some(dest) = self.stat_item(&to).await?
            && !(case_only && same_href(&dest, &src) && dest.is_dir == src.is_dir)
        {
            if !overwrite {
                return Err(BackendError::AlreadyExists(to));
            }
            if dest.is_dir || src.is_dir {
                return Err(BackendError::AlreadyExists(format!("{to} exists and directories are never overwritten")));
            }
        }
        let destination = self.url_for(&to, src.is_dir);
        let resp = self
            .request(dav_method(b"MOVE")?, &self.url_for(&from, src.is_dir))
            .header("Destination", destination)
            .header("Overwrite", if overwrite { "T" } else { "F" })
            .send()
            .await
            .map_err(map_reqwest)?;
        match resp.status() {
            StatusCode::CREATED | StatusCode::NO_CONTENT | StatusCode::OK => {}
            StatusCode::PRECONDITION_FAILED => return Err(BackendError::AlreadyExists(to)),
            StatusCode::CONFLICT => {
                return Err(BackendError::NotFound(format!("the parent folder of {to} does not exist")));
            }
            _ => return Err(self.error_for(resp, &from).await),
        }
        Ok(match self.stat_item(&to).await? {
            Some(item) => self.entry_of(&item, &to),
            None => self.entry_of(&src, &to),
        })
    }

    pub async fn delete(&self, path: &str, recursive: bool) -> BackendResult<()> {
        self.ensure_writable()?;
        let rel = normalize_rel_path(path)?;
        if rel.is_empty() {
            return Err(BackendError::InvalidInput("the folder root cannot be deleted".into()));
        }
        let item = self.stat_item(&rel).await?.ok_or_else(|| BackendError::NotFound(rel.clone()))?;
        if item.is_dir && !recursive && !self.list(&rel).await?.is_empty() {
            return Err(BackendError::InvalidInput(format!(
                "{rel} is not empty: pass recursive to delete it with its content"
            )));
        }
        let resp = self.request(Method::DELETE, &self.url_for(&rel, item.is_dir)).send().await.map_err(map_reqwest)?;
        match resp.status() {
            StatusCode::NO_CONTENT | StatusCode::OK | StatusCode::ACCEPTED => Ok(()),
            _ => Err(self.error_for(resp, &rel).await),
        }
    }

    /// Name search by walking the tree breadth-first (WebDAV has no portable server-side
    /// search). Content search is not available: `query.content` is ignored.
    pub async fn search(&self, query: &FileSearchQuery) -> BackendResult<Vec<FileSearchHit>> {
        let matcher = NameMatcher::new(&query.query)?;
        let start = normalize_rel_path(&query.path)?;
        let cap = names::result_cap(query.max_results);
        let deadline = Instant::now() + SEARCH_TIME_BUDGET;
        let mut queue = VecDeque::from([start]);
        let mut hits = Vec::new();
        let mut listed = 0usize;
        while let Some(dir) = queue.pop_front() {
            if listed >= SEARCH_MAX_DIRS || Instant::now() > deadline {
                tracing::debug!("WebDAV search stopped early after {listed} directories");
                break;
            }
            listed += 1;
            let entries = match self.list(&dir).await {
                Ok(e) => e,
                // The start directory must exist; subdirectories that vanish are skipped.
                Err(e) if listed == 1 => return Err(e),
                Err(e) => {
                    tracing::debug!("WebDAV search: skipping {dir}: {e}");
                    continue;
                }
            };
            for entry in entries {
                if entry.kind == FileKind::Dir {
                    queue.push_back(entry.path.clone());
                }
                if matcher.matches(&entry.name) {
                    hits.push(FileSearchHit { entry, line: None, snippet: None });
                    if hits.len() >= cap {
                        return Ok(hits);
                    }
                }
            }
        }
        Ok(hits)
    }
}

fn dav_method(name: &'static [u8]) -> BackendResult<Method> {
    Method::from_bytes(name).map_err(|e| BackendError::Other(format!("invalid HTTP method: {e}")))
}

fn display(rel: &str) -> &str {
    if rel.is_empty() { "the folder root" } else { rel }
}

fn encode_rel(rel: &str) -> String {
    rel.split('/').map(|s| utf8_percent_encode(s, SEGMENT).to_string()).collect::<Vec<_>>().join("/")
}

fn decode_path(path: &str) -> String {
    percent_decode_str(path).decode_utf8_lossy().into_owned()
}

/// Builds the DAV endpoint from the configured base URL (see the module docs).
pub fn dav_endpoint(base_url: &str, username: &str) -> BackendResult<Url> {
    let mut url =
        Url::parse(base_url.trim()).map_err(|e| BackendError::InvalidInput(format!("invalid server address: {e}")))?;
    if url.scheme() != "https" && url.scheme() != "http" {
        return Err(BackendError::InvalidInput("the server address must start with https:// or http://".into()));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(BackendError::InvalidInput(
            "do not put credentials in the server address: use the username and password fields".into(),
        ));
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err(BackendError::InvalidInput("the server address has no host".into()));
    }
    url.set_query(None);
    url.set_fragment(None);
    let path = url.path().trim_end_matches('/').to_owned();
    let decoded = decode_path(&path).to_lowercase();
    let is_dav =
        decoded.contains("/remote.php") || decoded.split('/').any(|s| matches!(s, "dav" | "webdav" | "remote.php"));
    let new_path =
        if is_dav { path } else { format!("{path}/remote.php/dav/files/{}", utf8_percent_encode(username, SEGMENT)) };
    url.set_path(&new_path);
    Ok(url)
}

/// Extracts `<s:message>` from a Nextcloud (sabre/dav) error body.
fn sabre_message(body: &str) -> Option<String> {
    let start = body.find("<s:message>")? + "<s:message>".len();
    let end = body[start..].find("</s:message>")? + start;
    let msg = body[start..end].trim();
    (!msg.is_empty()).then(|| msg.chars().take(300).collect())
}

/// Parses a `207 Multi-Status` body (namespace aware: any prefix bound to `DAV:` works).
pub fn parse_multistatus(xml: &str) -> BackendResult<Vec<DavItem>> {
    let mut reader = quick_xml::NsReader::from_str(xml);
    let mut stack: Vec<Option<String>> = Vec::new();
    let mut text = String::new();
    let mut items = Vec::new();
    let mut current: Option<(DavItem, Option<u16>)> = None;
    let mut propstat: Option<(DavItem, Option<u16>)> = None;

    loop {
        let event =
            reader.read_resolved_event().map_err(|e| BackendError::Protocol(format!("invalid WebDAV XML: {e}")))?;
        match event {
            (ns, Event::Start(e)) => {
                let name = dav_local_name(&ns, e.local_name().as_ref());
                text.clear();
                on_start(name.as_deref(), &mut current, &mut propstat);
                stack.push(name);
            }
            (ns, Event::Empty(e)) => {
                let name = dav_local_name(&ns, e.local_name().as_ref());
                on_start(name.as_deref(), &mut current, &mut propstat);
                on_end(
                    name.as_deref(),
                    "",
                    stack.last().cloned().flatten().as_deref(),
                    &mut current,
                    &mut propstat,
                    &mut items,
                );
            }
            (_, Event::End(_)) => {
                let name = stack.pop().flatten();
                let parent = stack.last().cloned().flatten();
                on_end(name.as_deref(), text.trim(), parent.as_deref(), &mut current, &mut propstat, &mut items);
                text.clear();
            }
            (_, Event::Text(t)) => text.push_str(&t.xml10_content()),
            (_, Event::CData(c)) => text.push_str(&c.xml10_content()),
            (_, Event::GeneralRef(r)) => {
                if let Ok(Some(ch)) = r.resolve_char_ref() {
                    text.push(ch);
                } else if let Some(s) = quick_xml::escape::resolve_predefined_entity(&r) {
                    text.push_str(s);
                }
            }
            (_, Event::Eof) => break,
            _ => {}
        }
    }
    Ok(items)
}

fn dav_local_name(ns: &ResolveResult<'_>, local: &str) -> Option<String> {
    match ns {
        ResolveResult::Bound(Namespace(uri)) if *uri == "DAV:" => Some(local.to_owned()),
        _ => None,
    }
}

fn on_start(
    name: Option<&str>,
    current: &mut Option<(DavItem, Option<u16>)>,
    propstat: &mut Option<(DavItem, Option<u16>)>,
) {
    match name {
        Some("response") => *current = Some((DavItem::default(), None)),
        Some("propstat") if current.is_some() => *propstat = Some((DavItem::default(), None)),
        Some("collection") => {
            if let Some((ps, _)) = propstat.as_mut() {
                ps.is_dir = true;
            }
        }
        _ => {}
    }
}

fn on_end(
    name: Option<&str>,
    text: &str,
    parent: Option<&str>,
    current: &mut Option<(DavItem, Option<u16>)>,
    propstat: &mut Option<(DavItem, Option<u16>)>,
    items: &mut Vec<DavItem>,
) {
    let Some(name) = name else { return };
    match name {
        "href" if parent == Some("response") => {
            if let Some((item, _)) = current.as_mut() {
                item.href = text.to_owned();
            }
        }
        "status" => {
            let code = parse_status_line(text);
            if let Some((_, status)) = propstat.as_mut() {
                *status = code;
            } else if let Some((_, status)) = current.as_mut() {
                *status = code;
            }
        }
        "getcontentlength" => {
            if let Some((ps, _)) = propstat.as_mut() {
                ps.size = text.parse().ok();
            }
        }
        "getlastmodified" => {
            if let Some((ps, _)) = propstat.as_mut() {
                ps.modified = chrono::DateTime::parse_from_rfc2822(text).ok().map(|d| d.with_timezone(&chrono::Utc));
            }
        }
        "getcontenttype" => {
            if let Some((ps, _)) = propstat.as_mut() {
                ps.mime = (!text.is_empty()).then(|| text.to_owned());
            }
        }
        "quota-available-bytes" => {
            if let Some((ps, _)) = propstat.as_mut() {
                ps.quota_available = text.parse().ok();
            }
        }
        "quota-used-bytes" => {
            if let Some((ps, _)) = propstat.as_mut() {
                ps.quota_used = text.parse().ok();
            }
        }
        "propstat" => {
            if let (Some((ps, status)), Some((item, _))) = (propstat.take(), current.as_mut())
                && status.is_none_or(|s| (200..300).contains(&s))
            {
                item.is_dir |= ps.is_dir;
                item.size = ps.size.or(item.size);
                item.modified = ps.modified.or(item.modified);
                item.mime = ps.mime.or(item.mime.take());
                item.quota_available = ps.quota_available.or(item.quota_available);
                item.quota_used = ps.quota_used.or(item.quota_used);
            }
        }
        "response" => {
            if let Some((item, status)) = current.take()
                && !item.href.is_empty()
                && status.is_none_or(|s| (200..300).contains(&s))
            {
                items.push(item);
            }
        }
        _ => {}
    }
}

/// `HTTP/1.1 200 OK` -> 200.
fn parse_status_line(line: &str) -> Option<u16> {
    line.split_whitespace().nth(1)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_normalization() {
        let e = |u: &str| dav_endpoint(u, "mario rossi").unwrap().to_string();
        assert_eq!(e("https://cloud.example.com"), "https://cloud.example.com/remote.php/dav/files/mario%20rossi");
        assert_eq!(e("https://cloud.example.com/"), "https://cloud.example.com/remote.php/dav/files/mario%20rossi");
        assert_eq!(e("https://x.org/nextcloud/"), "https://x.org/nextcloud/remote.php/dav/files/mario%20rossi");
        assert_eq!(e("https://x.org/remote.php/dav/files/mario/"), "https://x.org/remote.php/dav/files/mario");
        assert_eq!(e("https://x.org/remote.php/webdav"), "https://x.org/remote.php/webdav");
        assert_eq!(e("https://dav.x.org/dav/"), "https://dav.x.org/dav");
        assert_eq!(e("https://x.org/a?b=c#d"), "https://x.org/a/remote.php/dav/files/mario%20rossi");
        assert!(dav_endpoint("ftp://x.org", "u").is_err());
        assert!(dav_endpoint("https://u:p@x.org", "u").is_err());
        assert!(dav_endpoint("not a url", "u").is_err());
    }

    #[test]
    fn segment_encoding() {
        assert_eq!(encode_rel("Documenti/Città & co/a#b?.txt"), "Documenti/Citt%C3%A0%20%26%20co/a%23b%3F.txt");
        assert_eq!(decode_path("/Citt%C3%A0%20%26%20co"), "/Città & co");
    }

    #[test]
    fn multistatus_parsing() {
        let xml = r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:" xmlns:s="http://sabredav.org/ns" xmlns:oc="http://owncloud.org/ns">
 <d:response>
  <d:href>/remote.php/dav/files/mario/Docs/</d:href>
  <d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype>
   <d:getlastmodified>Tue, 15 Dec 2026 10:00:00 GMT</d:getlastmodified></d:prop>
   <d:status>HTTP/1.1 200 OK</d:status></d:propstat>
  <d:propstat><d:prop><d:getcontentlength/><d:getcontenttype/></d:prop>
   <d:status>HTTP/1.1 404 Not Found</d:status></d:propstat>
 </d:response>
 <D:response xmlns:D="DAV:">
  <D:href>/remote.php/dav/files/mario/Docs/Citt%C3%A0%20&amp;%20co.txt</D:href>
  <D:propstat><D:prop><D:resourcetype/><D:getcontentlength>1234</D:getcontentlength>
   <D:getcontenttype>text/plain</D:getcontenttype>
   <D:getlastmodified>Wed, 16 Dec 2026 08:30:00 GMT</D:getlastmodified></D:prop>
   <D:status>HTTP/1.1 200 OK</D:status></D:propstat>
 </D:response>
 <d:response><d:href>/remote.php/dav/files/mario/Docs/gone</d:href><d:status>HTTP/1.1 404 Not Found</d:status></d:response>
</d:multistatus>"#;
        let items = parse_multistatus(xml).unwrap();
        assert_eq!(items.len(), 2);
        assert!(items[0].is_dir);
        assert_eq!(items[0].size, None);
        assert_eq!(items[0].modified.unwrap().to_rfc3339(), "2026-12-15T10:00:00+00:00");
        assert!(!items[1].is_dir);
        assert_eq!(items[1].href, "/remote.php/dav/files/mario/Docs/Citt%C3%A0%20&%20co.txt");
        assert_eq!(items[1].size, Some(1234));
        assert_eq!(items[1].mime.as_deref(), Some("text/plain"));
        assert!(parse_multistatus("<d:multistatus xmlns:d=\"DAV:\"><d:response>").is_ok_and(|v| v.is_empty()));
        assert!(parse_multistatus("<a></b>").is_err());
    }

    #[test]
    fn sabre_errors() {
        let body = r#"<d:error xmlns:d="DAV:" xmlns:s="http://sabredav.org/ns"><s:exception>Sabre\DAV\Exception\Locked</s:exception><s:message>File is locked</s:message></d:error>"#;
        assert_eq!(sabre_message(body).as_deref(), Some("File is locked"));
        assert_eq!(sabre_message("nothing"), None);
        assert_eq!(parse_status_line("HTTP/1.1 207 Multi-Status"), Some(207));
    }
}
