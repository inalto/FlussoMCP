//! # flusso-files
//!
//! Implementation of [`flusso_core::backend::StorageBackend`] for every folder provider, behind
//! one dispatching type, [`FilesBackend`]:
//!
//! - **local**: folders on this machine, strictly confined to the configured root
//!   (see [`local`] for the path-safety rules);
//! - **webdav**: Nextcloud / ownCloud and other WebDAV servers (basic auth with an app password);
//! - **gdrive**: Google Drive API v3 (OAuth tokens with automatic refresh; refreshed tokens are
//!   handed to [`flusso_core::backend::SecretSink`]).
//!
//! [`gdrive_oauth::OAuthFlows`] runs the Google OAuth flow for installed apps (PKCE + loopback
//! redirect on `127.0.0.1`) and returns the secret JSON to store under `folder:<id>`.
//!
//! Text files in UTF-16 or legacy 8-bit encodings are transcoded to UTF-8 by
//! [`FilesBackend`]'s `read` (see [`text`]), so the AI receives them as text.

pub mod gdrive_oauth;
pub mod local;
pub mod names;
pub mod text;

mod gdrive;
mod http;
mod webdav;

use std::sync::Arc;

use async_trait::async_trait;
use flusso_core::backend::{
    ConnectionReport, FileBytes, FileEntry, FileSearchHit, FileSearchQuery, FileStat, StorageCtx, WriteOptions,
};
use flusso_core::models::{Folder, FolderConfig};
use flusso_core::{BackendError, BackendResult, StorageBackend};

pub use gdrive_oauth::{GDRIVE_SCOPE, GdriveAuthorized, GdriveEndpoints, GdriveSecret, OAuthFlows};

use crate::http::HttpClients;
use crate::local::LocalRoot;

/// Installs the process-wide rustls crypto provider (ring) used by every `reqwest` client of the
/// app. reqwest is built without a bundled provider, so any other `reqwest::Client` in the same
/// process (tests, the desktop shell) must call this before being built. Idempotent.
pub fn install_crypto_provider() {
    // The ring provider is deprecated only because it lacks post-quantum key exchange.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
}

/// The storage backend used by the engine: dispatches every call on `ctx.folder.provider()`.
#[derive(Debug, Clone)]
pub struct FilesBackend {
    http: Arc<HttpClients>,
    google: Arc<GdriveEndpoints>,
}

impl Default for FilesBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl FilesBackend {
    pub fn new() -> Self {
        Self::with_gdrive_endpoints(GdriveEndpoints::default())
    }

    /// Uses custom Google endpoints (tests, proxies).
    pub fn with_gdrive_endpoints(endpoints: GdriveEndpoints) -> Self {
        Self { http: Arc::new(HttpClients::default()), google: Arc::new(endpoints) }
    }

    fn webdav<'a>(&'a self, ctx: &'a StorageCtx<'a>) -> BackendResult<webdav::Dav<'a>> {
        let FolderConfig::Webdav(cfg) = &ctx.folder.config else {
            return Err(BackendError::InvalidInput("not a WebDAV folder".into()));
        };
        webdav::Dav::new(self.http.dav()?, cfg, ctx.secret, ctx.folder.is_writable())
    }

    fn gdrive<'a>(&'a self, ctx: &'a StorageCtx<'a>) -> BackendResult<gdrive::Drive<'a>> {
        let FolderConfig::Gdrive(cfg) = &ctx.folder.config else {
            return Err(BackendError::InvalidInput("not a Google Drive folder".into()));
        };
        gdrive::Drive::new(
            self.http.google()?,
            &self.google,
            cfg,
            ctx.secret,
            ctx.secret_sink,
            ctx.folder.is_writable(),
        )
    }
}

/// Runs blocking filesystem work for a local folder off the async runtime.
async fn local<T, F>(folder: &Folder, f: F) -> BackendResult<T>
where
    T: Send + 'static,
    F: FnOnce(&LocalRoot) -> BackendResult<T> + Send + 'static,
{
    let folder = folder.clone();
    tokio::task::spawn_blocking(move || {
        let root = LocalRoot::from_folder(&folder)?;
        f(&root)
    })
    .await
    .map_err(|e| BackendError::Other(format!("background task failed: {e}")))?
}

fn ensure_writable(folder: &Folder) -> BackendResult<()> {
    if folder.is_writable() {
        Ok(())
    } else {
        Err(BackendError::ReadOnly(format!("folder '{}' is read only", folder.name)))
    }
}

/// Transcodes legacy-encoded text to UTF-8 (binary data is left untouched).
fn normalize_read(mut bytes: FileBytes) -> FileBytes {
    let normalized = text::normalize_text(std::mem::take(&mut bytes.data), bytes.truncated);
    if let Some(from) = normalized.transcoded_from {
        tracing::debug!("{}: transcoded from {from} to UTF-8", bytes.entry.path);
    }
    bytes.data = normalized.data;
    bytes
}

#[async_trait]
impl StorageBackend for FilesBackend {
    async fn test_connection(&self, ctx: &StorageCtx<'_>) -> BackendResult<ConnectionReport> {
        match &ctx.folder.config {
            FolderConfig::Local(_) => local(ctx.folder, |r| r.test_connection()).await,
            FolderConfig::Webdav(_) => self.webdav(ctx)?.test_connection().await,
            FolderConfig::Gdrive(_) => self.gdrive(ctx)?.test_connection().await,
        }
    }

    async fn list(&self, ctx: &StorageCtx<'_>, path: &str) -> BackendResult<Vec<FileEntry>> {
        match &ctx.folder.config {
            FolderConfig::Local(_) => {
                let path = path.to_owned();
                local(ctx.folder, move |r| r.list(&path)).await
            }
            FolderConfig::Webdav(_) => self.webdav(ctx)?.list(path).await,
            FolderConfig::Gdrive(_) => self.gdrive(ctx)?.list(path).await,
        }
    }

    async fn stat(&self, ctx: &StorageCtx<'_>, path: &str) -> BackendResult<Option<FileStat>> {
        match &ctx.folder.config {
            FolderConfig::Local(_) => {
                let path = path.to_owned();
                local(ctx.folder, move |r| r.stat(&path)).await
            }
            FolderConfig::Webdav(_) => self.webdav(ctx)?.stat(path).await,
            FolderConfig::Gdrive(_) => self.gdrive(ctx)?.stat(path).await,
        }
    }

    async fn read(&self, ctx: &StorageCtx<'_>, path: &str, max_bytes: u64) -> BackendResult<FileBytes> {
        let bytes = match &ctx.folder.config {
            FolderConfig::Local(_) => {
                let path = path.to_owned();
                local(ctx.folder, move |r| r.read(&path, max_bytes)).await?
            }
            FolderConfig::Webdav(_) => self.webdav(ctx)?.read(path, max_bytes).await?,
            FolderConfig::Gdrive(_) => self.gdrive(ctx)?.read(path, max_bytes).await?,
        };
        Ok(normalize_read(bytes))
    }

    async fn search(&self, ctx: &StorageCtx<'_>, query: &FileSearchQuery) -> BackendResult<Vec<FileSearchHit>> {
        match &ctx.folder.config {
            FolderConfig::Local(_) => {
                let query = query.clone();
                local(ctx.folder, move |r| r.search(&query)).await
            }
            FolderConfig::Webdav(_) => self.webdav(ctx)?.search(query).await,
            FolderConfig::Gdrive(_) => self.gdrive(ctx)?.search(query).await,
        }
    }

    async fn write(
        &self,
        ctx: &StorageCtx<'_>,
        path: &str,
        data: &[u8],
        options: &WriteOptions,
    ) -> BackendResult<FileEntry> {
        ensure_writable(ctx.folder)?;
        match &ctx.folder.config {
            FolderConfig::Local(_) => {
                let (path, data, options) = (path.to_owned(), data.to_vec(), *options);
                local(ctx.folder, move |r| r.write(&path, &data, &options)).await
            }
            FolderConfig::Webdav(_) => self.webdav(ctx)?.write(path, data, options).await,
            FolderConfig::Gdrive(_) => self.gdrive(ctx)?.write(path, data, options).await,
        }
    }

    async fn mkdir(&self, ctx: &StorageCtx<'_>, path: &str, parents: bool) -> BackendResult<FileEntry> {
        ensure_writable(ctx.folder)?;
        match &ctx.folder.config {
            FolderConfig::Local(_) => {
                let path = path.to_owned();
                local(ctx.folder, move |r| r.mkdir(&path, parents)).await
            }
            FolderConfig::Webdav(_) => self.webdav(ctx)?.mkdir(path, parents).await,
            FolderConfig::Gdrive(_) => self.gdrive(ctx)?.mkdir(path, parents).await,
        }
    }

    async fn rename(&self, ctx: &StorageCtx<'_>, from: &str, to: &str, overwrite: bool) -> BackendResult<FileEntry> {
        ensure_writable(ctx.folder)?;
        match &ctx.folder.config {
            FolderConfig::Local(_) => {
                let (from, to) = (from.to_owned(), to.to_owned());
                local(ctx.folder, move |r| r.rename(&from, &to, overwrite)).await
            }
            FolderConfig::Webdav(_) => self.webdav(ctx)?.rename(from, to, overwrite).await,
            FolderConfig::Gdrive(_) => self.gdrive(ctx)?.rename(from, to, overwrite).await,
        }
    }

    async fn delete(&self, ctx: &StorageCtx<'_>, path: &str, recursive: bool) -> BackendResult<()> {
        ensure_writable(ctx.folder)?;
        match &ctx.folder.config {
            FolderConfig::Local(_) => {
                let path = path.to_owned();
                local(ctx.folder, move |r| r.delete(&path, recursive)).await
            }
            FolderConfig::Webdav(_) => self.webdav(ctx)?.delete(path, recursive).await,
            FolderConfig::Gdrive(_) => self.gdrive(ctx)?.delete(path, recursive).await,
        }
    }
}
