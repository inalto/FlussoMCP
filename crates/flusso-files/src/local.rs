//! Local folders.
//!
//! Every operation is confined to the configured root:
//! 1. the relative path is validated with `normalize_rel_path` (absolute paths, drive prefixes,
//!    UNC, `..`, NUL and control characters are rejected) and, on Windows, every segment is
//!    checked against reserved device names, alternate data streams (`:`), forbidden characters
//!    and trailing dots/spaces;
//! 2. the root is canonicalized and the target (or, for a path that does not exist yet, its
//!    nearest existing ancestor) is canonicalized too and must stay under the canonical root,
//!    so symlinks and junctions cannot lead outside; dangling links are refused;
//! 3. writes are refused on read-only folders (defence in depth: the engine checks first).
//!
//! Blocking filesystem work runs on `spawn_blocking`.
//!
//! Known limit: checks and the following operation are not atomic (TOCTOU). A process that
//! can already write inside the root could swap a directory for a link between the check and
//! the operation; the threat model is the AI, which only acts through this backend.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use flusso_core::backend::{
    ConnectionReport, FileBytes, FileEntry, FileKind, FileSearchHit, FileSearchQuery, WriteOptions, file_name_of,
    normalize_rel_path,
};
use flusso_core::models::{Folder, FolderConfig};
use flusso_core::{BackendError, BackendResult, Timestamp};

use crate::names::{self, NameMatcher};
use crate::text;

/// Largest file inspected by a content search.
pub const CONTENT_SEARCH_MAX_FILE: u64 = 4 * 1024 * 1024;
/// Time budget of a search; the hits found so far are returned when it runs out.
pub const SEARCH_TIME_BUDGET: Duration = Duration::from_secs(10);
/// Maximum number of directory entries a search visits.
pub const SEARCH_MAX_VISITED: usize = 200_000;
/// Maximum directory depth a search descends into.
pub const SEARCH_MAX_DEPTH: usize = 64;
/// Hard cap on a single read, whatever `max_bytes` says.
pub const MAX_READ_BYTES: u64 = 64 * 1024 * 1024;

/// Validated root of a local folder.
#[derive(Debug, Clone)]
pub struct LocalRoot {
    /// Canonical absolute root.
    root: PathBuf,
    /// Display name for the root entry.
    name: String,
    writable: bool,
}

impl LocalRoot {
    pub fn from_folder(folder: &Folder) -> BackendResult<Self> {
        let FolderConfig::Local(cfg) = &folder.config else {
            return Err(BackendError::InvalidInput("not a local folder".into()));
        };
        Self::open(Path::new(&cfg.path), &folder.name, folder.is_writable())
    }

    pub fn open(path: &Path, name: &str, writable: bool) -> BackendResult<Self> {
        if path.as_os_str().is_empty() || !path.is_absolute() {
            return Err(BackendError::InvalidInput(format!("the folder path must be absolute: {}", path.display())));
        }
        let root = fs::canonicalize(path).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => BackendError::NotFound(format!("folder {} does not exist", path.display())),
            _ => io_error(e, &path.display().to_string()),
        })?;
        if !root.is_dir() {
            return Err(BackendError::InvalidInput(format!("{} is not a directory", path.display())));
        }
        Ok(Self { root, name: name.to_owned(), writable })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn ensure_writable(&self) -> BackendResult<()> {
        if self.writable { Ok(()) } else { Err(BackendError::ReadOnly("this folder is read only".into())) }
    }

    /// Normalizes and validates `rel` and returns it with the absolute path, checked to stay in
    /// the root (following links, also for the not-yet-existing tail).
    pub fn resolve(&self, rel: &str) -> BackendResult<(String, PathBuf)> {
        let (rel, full) = self.join(rel)?;
        self.check_inside(&full, &rel)?;
        Ok((rel, full))
    }

    /// Like [`Self::resolve`] but the last component is not followed if it is a link (delete or
    /// move a link itself). Only the parent chain is checked.
    fn resolve_nofollow(&self, rel: &str) -> BackendResult<(String, PathBuf)> {
        let (rel, full) = self.join(rel)?;
        match full.parent() {
            Some(parent) if !rel.is_empty() => self.check_inside(parent, &rel)?,
            _ => self.check_inside(&full, &rel)?,
        }
        Ok((rel, full))
    }

    fn join(&self, rel: &str) -> BackendResult<(String, PathBuf)> {
        let rel = normalize_rel_path(rel)?;
        let mut full = self.root.clone();
        for seg in rel.split('/').filter(|s| !s.is_empty()) {
            validate_segment(seg)?;
            full.push(seg);
        }
        Ok((rel, full))
    }

    /// Canonicalizes `full` (or its nearest existing ancestor) and verifies it stays under the
    /// canonical root.
    fn check_inside(&self, full: &Path, rel: &str) -> BackendResult<()> {
        let mut cur = full;
        loop {
            match fs::symlink_metadata(cur) {
                Ok(_) => {
                    return match fs::canonicalize(cur) {
                        Ok(canonical) if canonical.starts_with(&self.root) => Ok(()),
                        Ok(_) => Err(BackendError::PathEscapesRoot(format!("{rel} resolves outside the folder"))),
                        // Exists (lstat) but cannot be resolved: a dangling or looping link.
                        Err(_) => Err(BackendError::PathEscapesRoot(format!("{rel} goes through a broken link"))),
                    };
                }
                Err(e) if is_not_found(&e) => match cur.parent() {
                    Some(parent) if parent.starts_with(&self.root) => cur = parent,
                    // Walked above the root: the root itself disappeared.
                    _ => return Err(BackendError::NotFound("the folder root no longer exists".into())),
                },
                Err(e) => return Err(io_error(e, rel)),
            }
        }
    }

    fn entry(&self, rel: &str, meta: &fs::Metadata) -> FileEntry {
        let name = if rel.is_empty() { self.name.clone() } else { file_name_of(rel).to_owned() };
        let is_dir = meta.is_dir();
        FileEntry {
            path: rel.to_owned(),
            mime: if is_dir { None } else { names::guess_mime(&name) },
            name,
            kind: if is_dir { FileKind::Dir } else { FileKind::File },
            size: if is_dir { None } else { Some(meta.len()) },
            modified: meta.modified().ok().map(system_time_to_ts),
        }
    }

    fn stat_entry(&self, rel: &str, full: &Path) -> BackendResult<FileEntry> {
        let meta = fs::metadata(full).map_err(|e| io_error(e, rel))?;
        Ok(self.entry(rel, &meta))
    }

    // ---------------------------------------------------------------------------------------
    // Operations (blocking)
    // ---------------------------------------------------------------------------------------

    pub fn test_connection(&self) -> BackendResult<ConnectionReport> {
        let started = Instant::now();
        let mut count = 0usize;
        let reader = fs::read_dir(&self.root).map_err(|e| io_error(e, "the folder"))?;
        for item in reader.take(100_000) {
            item.map_err(|e| io_error(e, "the folder"))?;
            count += 1;
        }
        let meta = fs::metadata(&self.root).map_err(|e| io_error(e, "the folder"))?;
        let mut details =
            vec![format!("Percorso: {}", display_path(&self.root)), format!("{count} elementi nella radice")];
        if self.writable && meta.permissions().readonly() {
            details.push("Attenzione: la cartella è di sola lettura nel sistema".into());
        }
        Ok(ConnectionReport {
            message: "Cartella raggiungibile".into(),
            latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            details,
        })
    }

    pub fn list(&self, rel: &str) -> BackendResult<Vec<FileEntry>> {
        let (rel, full) = self.resolve(rel)?;
        let meta = fs::metadata(&full).map_err(|e| io_error(e, &rel))?;
        if !meta.is_dir() {
            return Err(BackendError::InvalidInput(format!("{rel} is not a directory")));
        }
        let mut out = Vec::new();
        for item in fs::read_dir(&full).map_err(|e| io_error(e, &rel))? {
            let item = item.map_err(|e| io_error(e, &rel))?;
            let Some(name) = item.file_name().to_str().map(str::to_owned) else {
                tracing::debug!("skipping a non UTF-8 file name in {rel}");
                continue;
            };
            let child_rel = flusso_core::backend::join_rel_path(&rel, &name);
            let path = item.path();
            let is_link = item.file_type().map(|t| t.is_symlink()).unwrap_or(false);
            if is_link && self.check_inside(&path, &child_rel).is_err() {
                // Links leading outside the root (or dangling) are hidden.
                continue;
            }
            match fs::metadata(&path) {
                Ok(meta) => out.push(self.entry(&child_rel, &meta)),
                Err(e) => tracing::debug!("skipping {child_rel}: {e}"),
            }
        }
        names::sort_entries(&mut out);
        Ok(out)
    }

    pub fn stat(&self, rel: &str) -> BackendResult<Option<FileEntry>> {
        let (rel, full) = self.resolve(rel)?;
        match fs::metadata(&full) {
            Ok(meta) => Ok(Some(self.entry(&rel, &meta))),
            Err(e) if is_not_found(&e) => Ok(None),
            Err(e) => Err(io_error(e, &rel)),
        }
    }

    pub fn read(&self, rel: &str, max_bytes: u64) -> BackendResult<FileBytes> {
        let (rel, full) = self.resolve(rel)?;
        let meta = fs::metadata(&full).map_err(|e| io_error(e, &rel))?;
        if meta.is_dir() {
            return Err(BackendError::InvalidInput(format!("{rel} is a directory")));
        }
        let cap = max_bytes.min(MAX_READ_BYTES);
        let file = fs::File::open(&full).map_err(|e| io_error(e, &rel))?;
        let mut data = Vec::with_capacity(usize::try_from(cap.min(meta.len())).unwrap_or(0));
        // Read one extra byte to detect truncation even if the size changed meanwhile.
        file.take(cap.saturating_add(1)).read_to_end(&mut data).map_err(|e| io_error(e, &rel))?;
        let truncated = data.len() as u64 > cap;
        if truncated {
            data.truncate(usize::try_from(cap).unwrap_or(usize::MAX));
        }
        Ok(FileBytes { entry: self.entry(&rel, &meta), data, truncated })
    }

    pub fn write(&self, rel: &str, data: &[u8], options: &WriteOptions) -> BackendResult<FileEntry> {
        self.ensure_writable()?;
        let (rel, full) = self.resolve(rel)?;
        if rel.is_empty() {
            return Err(BackendError::InvalidInput("a file name is required".into()));
        }
        // An (in-root, checked by resolve) symlink is written through, like the preview and
        // stat describe it: the rename below would otherwise replace the link itself and leave
        // its target untouched.
        let full = match fs::symlink_metadata(&full) {
            Ok(m) if m.file_type().is_symlink() => fs::canonicalize(&full).map_err(|e| io_error(e, &rel))?,
            _ => full,
        };
        let parent = full.parent().ok_or_else(|| BackendError::InvalidInput("a file name is required".into()))?;
        match fs::metadata(&full) {
            Ok(meta) if meta.is_dir() => {
                return Err(BackendError::AlreadyExists(format!("{rel} is an existing directory")));
            }
            Ok(_) if !options.overwrite => return Err(BackendError::AlreadyExists(rel)),
            Ok(_) => {}
            Err(e) if is_not_found(&e) => {}
            Err(e) => return Err(io_error(e, &rel)),
        }
        match fs::metadata(parent) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Err(BackendError::InvalidInput(format!("the parent of {rel} is not a directory"))),
            Err(e) if is_not_found(&e) && options.create_parents => {
                fs::create_dir_all(parent).map_err(|e| io_error(e, &rel))?;
                // Re-check after creating: nothing may have redirected the new chain.
                self.check_inside(parent, &rel)?;
            }
            Err(e) if is_not_found(&e) => {
                return Err(BackendError::NotFound(format!("the parent folder of {rel} does not exist")));
            }
            Err(e) => return Err(io_error(e, &rel)),
        }
        // Atomic write: temp file in the same directory, flushed, then renamed over the target.
        let mut builder = tempfile::Builder::new();
        builder.prefix(".flusso-tmp-").suffix(".part");
        // A new file gets the usual 0666 & !umask (like any program creating a file), not the
        // private 0600 of temporary files; a replaced file keeps its own mode (below).
        #[cfg(unix)]
        builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o666));
        let mut tmp = builder.tempfile_in(parent).map_err(|e| io_error(e, &rel))?;
        tmp.write_all(data).map_err(|e| io_error(e, &rel))?;
        tmp.as_file().sync_all().map_err(|e| io_error(e, &rel))?;
        #[cfg(unix)]
        if let Ok(meta) = fs::metadata(&full) {
            // Keep the permissions of the file being replaced.
            let _ = fs::set_permissions(tmp.path(), meta.permissions());
        }
        if options.overwrite {
            tmp.persist(&full).map_err(|e| io_error(e.error, &rel))?;
        } else {
            tmp.persist_noclobber(&full).map_err(|e| match e.error.kind() {
                io::ErrorKind::AlreadyExists => BackendError::AlreadyExists(rel.clone()),
                _ => io_error(e.error, &rel),
            })?;
        }
        self.stat_entry(&rel, &full)
    }

    pub fn mkdir(&self, rel: &str, parents: bool) -> BackendResult<FileEntry> {
        self.ensure_writable()?;
        let (rel, full) = self.resolve(rel)?;
        if rel.is_empty() {
            return Err(BackendError::InvalidInput("a directory name is required".into()));
        }
        match fs::metadata(&full) {
            Ok(meta) if meta.is_dir() && parents => return Ok(self.entry(&rel, &meta)),
            Ok(_) => return Err(BackendError::AlreadyExists(rel)),
            Err(e) if is_not_found(&e) => {}
            Err(e) => return Err(io_error(e, &rel)),
        }
        let result = if parents { fs::create_dir_all(&full) } else { fs::create_dir(&full) };
        result.map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => BackendError::NotFound(format!("the parent folder of {rel} does not exist")),
            _ => io_error(e, &rel),
        })?;
        self.check_inside(&full, &rel)?;
        self.stat_entry(&rel, &full)
    }

    pub fn rename(&self, from: &str, to: &str, overwrite: bool) -> BackendResult<FileEntry> {
        self.ensure_writable()?;
        let (from_rel, from_full) = self.resolve_nofollow(from)?;
        let (to_rel, to_full) = self.resolve(to)?;
        if from_rel.is_empty() || to_rel.is_empty() {
            return Err(BackendError::InvalidInput("the folder root cannot be moved or replaced".into()));
        }
        if from_rel == to_rel {
            return Err(BackendError::InvalidInput("source and destination are the same".into()));
        }
        if to_rel.starts_with(&format!("{from_rel}/")) {
            return Err(BackendError::InvalidInput("a directory cannot be moved inside itself".into()));
        }
        let src_meta = fs::symlink_metadata(&from_full).map_err(|e| io_error(e, &from_rel))?;
        let to_parent = to_full.parent().ok_or_else(|| BackendError::InvalidInput("invalid destination".into()))?;
        match fs::metadata(to_parent) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => return Err(BackendError::InvalidInput(format!("the parent of {to_rel} is not a directory"))),
            Err(e) if is_not_found(&e) => {
                return Err(BackendError::NotFound(format!("the parent folder of {to_rel} does not exist")));
            }
            Err(e) => return Err(io_error(e, &to_rel)),
        }
        match fs::symlink_metadata(&to_full) {
            Ok(dest_meta) => {
                let same_file = same_file(&from_full, &to_full);
                if !same_file {
                    if !overwrite {
                        return Err(BackendError::AlreadyExists(to_rel));
                    }
                    if dest_meta.is_dir() || src_meta.is_dir() {
                        return Err(BackendError::AlreadyExists(format!(
                            "{to_rel} exists and directories are never overwritten"
                        )));
                    }
                }
            }
            Err(e) if is_not_found(&e) => {}
            Err(e) => return Err(io_error(e, &to_rel)),
        }
        fs::rename(&from_full, &to_full).map_err(|e| io_error(e, &from_rel))?;
        match fs::metadata(&to_full) {
            Ok(meta) => Ok(self.entry(&to_rel, &meta)),
            // A moved link whose target is unreachable: describe the link itself.
            Err(_) => Ok(self.entry(&to_rel, &src_meta)),
        }
    }

    pub fn delete(&self, rel: &str, recursive: bool) -> BackendResult<()> {
        self.ensure_writable()?;
        let (rel, full) = self.resolve_nofollow(rel)?;
        if rel.is_empty() {
            return Err(BackendError::InvalidInput("the folder root cannot be deleted".into()));
        }
        let meta = fs::symlink_metadata(&full).map_err(|e| io_error(e, &rel))?;
        if meta.file_type().is_symlink() {
            // Remove the link only, never its target.
            return remove_link(&full).map_err(|e| io_error(e, &rel));
        }
        // Not a link: the full path must resolve inside (it does, since the parent does and
        // the last component is a real entry), check anyway for junction-like reparse points.
        self.check_inside(&full, &rel)?;
        if meta.is_dir() {
            let res = if recursive { fs::remove_dir_all(&full) } else { fs::remove_dir(&full) };
            res.map_err(|e| {
                if !recursive && is_dir_not_empty(&e, &full) {
                    BackendError::InvalidInput(format!(
                        "{rel} is not empty: pass recursive to delete it with its content"
                    ))
                } else {
                    io_error(e, &rel)
                }
            })
        } else {
            fs::remove_file(&full).map_err(|e| io_error(e, &rel))
        }
    }

    pub fn search(&self, query: &FileSearchQuery) -> BackendResult<Vec<FileSearchHit>> {
        let matcher = NameMatcher::new(&query.query)?;
        let (start_rel, start_full) = self.resolve(&query.path)?;
        let meta = fs::metadata(&start_full).map_err(|e| io_error(e, &start_rel))?;
        if !meta.is_dir() {
            return Err(BackendError::InvalidInput(format!("{start_rel} is not a directory")));
        }
        let cap = names::result_cap(query.max_results);
        let deadline = Instant::now() + SEARCH_TIME_BUDGET;
        let content_needle = (query.content && !matcher.is_glob()).then(|| matcher.text().to_owned());
        let mut hits = Vec::new();
        let mut visited = 0usize;
        // Depth-first, sorted, links never followed.
        let mut stack: Vec<(String, PathBuf, usize)> = vec![(start_rel, start_full, 0)];
        'walk: while let Some((dir_rel, dir_full, depth)) = stack.pop() {
            let Ok(reader) = fs::read_dir(&dir_full) else { continue };
            let mut children: Vec<(String, fs::DirEntry)> = reader
                .filter_map(Result::ok)
                .filter_map(|e| e.file_name().to_str().map(|n| (n.to_owned(), e)))
                .collect();
            children.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()).then_with(|| a.0.cmp(&b.0)));
            let mut subdirs = Vec::new();
            for (name, item) in children {
                visited += 1;
                if visited > SEARCH_MAX_VISITED || Instant::now() > deadline {
                    tracing::debug!("local search stopped early after {visited} entries");
                    break 'walk;
                }
                let Ok(file_type) = item.file_type() else { continue };
                if file_type.is_symlink() {
                    continue;
                }
                let child_rel = flusso_core::backend::join_rel_path(&dir_rel, &name);
                let Ok(meta) = item.metadata() else { continue };
                if matcher.matches(&name) {
                    hits.push(FileSearchHit { entry: self.entry(&child_rel, &meta), line: None, snippet: None });
                } else if let Some(needle) = &content_needle
                    && meta.is_file()
                    && meta.len() <= CONTENT_SEARCH_MAX_FILE
                    && let Some((line, snippet)) = content_match(&item.path(), needle)
                {
                    hits.push(FileSearchHit {
                        entry: self.entry(&child_rel, &meta),
                        line: Some(line),
                        snippet: Some(snippet),
                    });
                }
                if hits.len() >= cap {
                    break 'walk;
                }
                if file_type.is_dir() && depth < SEARCH_MAX_DEPTH {
                    subdirs.push((child_rel, item.path(), depth + 1));
                }
            }
            // Reverse so the stack pops them in name order.
            stack.extend(subdirs.into_iter().rev());
        }
        Ok(hits)
    }
}

fn content_match(path: &Path, needle: &str) -> Option<(u32, String)> {
    let data = fs::read(path).ok()?;
    if text::has_nul(&data) && encoding_rs::Encoding::for_bom(&data).is_none() {
        return None;
    }
    let decoded = text::decode_for_search(&data)?;
    names::find_line(&decoded, needle)
}

/// Windows-specific segment rules (no-ops elsewhere except control characters, already
/// rejected by `normalize_rel_path`).
pub fn validate_segment(seg: &str) -> BackendResult<()> {
    if cfg!(windows) { validate_windows_segment(seg) } else { Ok(()) }
}

/// Device names, alternate data streams, forbidden characters and trailing dots/spaces are
/// rejected: Windows silently strips or reinterprets them, which could alias other files.
pub fn validate_windows_segment(seg: &str) -> BackendResult<()> {
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1",
        "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if let Some(bad) = seg.chars().find(|c| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*')) {
        return Err(BackendError::InvalidInput(format!("character '{bad}' is not allowed in file names: {seg}")));
    }
    if seg.ends_with('.') || seg.ends_with(' ') {
        return Err(BackendError::InvalidInput(format!("file names cannot end with a dot or a space: '{seg}'")));
    }
    let stem = seg.split('.').next().unwrap_or(seg).trim_end();
    let upper = stem.to_ascii_uppercase();
    // Superscript digits are also device names (COM¹, LPT²...).
    let normalized = upper.replace(['¹', '²', '³'], "1");
    if RESERVED.contains(&normalized.as_str()) || upper == "CONIN$" || upper == "CONOUT$" {
        return Err(BackendError::InvalidInput(format!("'{seg}' is a reserved device name on Windows")));
    }
    Ok(())
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

fn remove_link(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        // Windows directory symlinks and junctions are removed as directories (the link only).
        Err(e) if cfg!(windows) => fs::remove_dir(path).map_err(|_| e),
        Err(e) => Err(e),
    }
}

fn is_not_found(e: &io::Error) -> bool {
    matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory)
}

fn is_dir_not_empty(e: &io::Error, path: &Path) -> bool {
    e.kind() == io::ErrorKind::DirectoryNotEmpty || fs::read_dir(path).map(|mut r| r.next().is_some()).unwrap_or(false)
}

fn system_time_to_ts(t: SystemTime) -> Timestamp {
    use chrono::SubsecRound;
    chrono::DateTime::<chrono::Utc>::from(t).trunc_subsecs(3)
}

fn display_path(p: &Path) -> String {
    let s = p.display().to_string();
    // Hide the Windows verbatim prefix added by canonicalize.
    s.strip_prefix(r"\\?\UNC\")
        .map(|r| format!(r"\\{r}"))
        .or_else(|| s.strip_prefix(r"\\?\").map(str::to_owned))
        .unwrap_or(s)
}

/// Maps an I/O error. `what` is the relative path (never an absolute host path, so messages
/// sent to the AI do not reveal the machine layout).
pub fn io_error(e: io::Error, what: &str) -> BackendError {
    let what = if what.is_empty() { "the folder root" } else { what };
    match e.kind() {
        io::ErrorKind::NotFound => BackendError::NotFound(what.to_owned()),
        io::ErrorKind::PermissionDenied => {
            BackendError::PermissionDenied(format!("{what}: access denied by the system"))
        }
        io::ErrorKind::AlreadyExists => BackendError::AlreadyExists(what.to_owned()),
        io::ErrorKind::NotADirectory => {
            BackendError::InvalidInput(format!("{what}: a path component is not a directory"))
        }
        io::ErrorKind::IsADirectory => BackendError::InvalidInput(format!("{what} is a directory")),
        io::ErrorKind::DirectoryNotEmpty => BackendError::InvalidInput(format!("{what} is not empty")),
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => {
            BackendError::TooLarge(format!("{what}: not enough disk space"))
        }
        io::ErrorKind::ReadOnlyFilesystem => BackendError::ReadOnly(format!("{what}: the file system is read only")),
        io::ErrorKind::InvalidFilename => BackendError::InvalidInput(format!("{what}: invalid file name")),
        io::ErrorKind::FileTooLarge => BackendError::TooLarge(what.to_owned()),
        io::ErrorKind::ResourceBusy | io::ErrorKind::ExecutableFileBusy => {
            BackendError::PermissionDenied(format!("{what} is in use by another program"))
        }
        io::ErrorKind::CrossesDevices => BackendError::Unsupported(format!("{what}: cannot move across devices")),
        _ => BackendError::Other(format!("{what}: {}", strip_paths(&e.to_string()))),
    }
}

/// Removes anything that looks like an absolute path from an OS error message.
fn strip_paths(msg: &str) -> String {
    msg.split_whitespace()
        .map(|w| {
            if w.starts_with('/') || w.starts_with(r"\\") || (w.len() > 2 && w.as_bytes()[1] == b':') {
                "<path>"
            } else {
                w
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}
