//! Local backend: path safety and every operation, through the dispatching `FilesBackend`.

mod common;

use std::fs;
use std::path::Path;

use flusso_core::backend::{
    BackendError, FileKind, FileSearchQuery, NoopSecretSink, StorageBackend, StorageCtx, WriteOptions,
};
use flusso_core::models::{FolderAccess, FolderConfig, LocalConfig};
use flusso_files::FilesBackend;
use flusso_files::local::validate_windows_segment;

fn local_folder(root: &Path, access: FolderAccess) -> flusso_core::models::Folder {
    common::folder(FolderConfig::Local(LocalConfig { path: root.display().to_string() }), access)
}

struct Fixture {
    _tmp: tempfile::TempDir,
    root: std::path::PathBuf,
    outside: std::path::PathBuf,
    folder: flusso_core::models::Folder,
    backend: FilesBackend,
}

impl Fixture {
    fn new(access: FolderAccess) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        let outside = tmp.path().join("outside");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret.txt"), "top secret").unwrap();
        let folder = local_folder(&root, access);
        Self { _tmp: tmp, root, outside, folder, backend: FilesBackend::new() }
    }

    fn ctx(&self) -> StorageCtx<'_> {
        StorageCtx { folder: &self.folder, secret: None, secret_sink: &NoopSecretSink }
    }
}

const NEW: WriteOptions = WriteOptions { overwrite: false, create_parents: false };
const OVERWRITE: WriteOptions = WriteOptions { overwrite: true, create_parents: false };
const PARENTS: WriteOptions = WriteOptions { overwrite: false, create_parents: true };

fn code<T: std::fmt::Debug>(r: Result<T, BackendError>) -> &'static str {
    r.expect_err("expected an error").code()
}

#[tokio::test]
async fn rejects_escaping_paths() {
    let fx = Fixture::new(FolderAccess::ReadWrite);
    let ctx = fx.ctx();
    let b = &fx.backend;
    let bad = [
        "..",
        "../outside/secret.txt",
        "a/../../outside",
        "a/..",
        "/etc/passwd",
        "\\Windows",
        "C:\\Windows",
        "c:/x",
        "\\\\server\\share\\x",
        "//server/share",
    ];
    for p in bad {
        assert_eq!(code(b.read(&ctx, p, 100).await), "path_escapes_root", "read {p}");
        assert_eq!(code(b.list(&ctx, p).await), "path_escapes_root", "list {p}");
        assert_eq!(code(b.write(&ctx, p, b"x", &PARENTS).await), "path_escapes_root", "write {p}");
        assert_eq!(code(b.delete(&ctx, p, true).await), "path_escapes_root", "delete {p}");
    }
    assert_eq!(code(b.read(&ctx, "a\0b", 10).await), "invalid_input");
    assert_eq!(code(b.read(&ctx, "a\nb", 10).await), "invalid_input");
    assert_eq!(code(b.rename(&ctx, "x", "../y", false).await), "path_escapes_root");
    // nothing was created outside the root
    assert!(!fx.outside.join("x").exists());
    assert_eq!(fs::read_dir(fx.outside.parent().unwrap()).unwrap().count(), 2);
}

#[test]
fn windows_segment_rules() {
    for bad in [
        "CON",
        "con.txt",
        "Nul",
        "COM1.log",
        "lpt9",
        "COM¹",
        "a:b",
        "file.txt:stream",
        "x?",
        "a*b",
        "a<b",
        "end.",
        "end ",
        "CONIN$",
    ] {
        assert!(validate_windows_segment(bad).is_err(), "{bad} must be rejected");
    }
    for ok in ["console.txt", "COM10", "a.b.c", ".hidden", "Città è"] {
        assert!(validate_windows_segment(ok).is_ok(), "{ok} must be accepted");
    }
}

#[cfg(windows)]
#[tokio::test]
async fn windows_reserved_names_rejected_by_backend() {
    let fx = Fixture::new(FolderAccess::ReadWrite);
    let ctx = fx.ctx();
    assert_eq!(code(fx.backend.write(&ctx, "con.txt", b"x", &NEW).await), "invalid_input");
    assert_eq!(code(fx.backend.write(&ctx, "a.txt:ads", b"x", &NEW).await), "invalid_input");
    assert_eq!(code(fx.backend.mkdir(&ctx, "dir.", false).await), "invalid_input");
}

/// Creates a directory link `link -> target`. Unix: symlink. Windows: a junction via `mklink /J`
/// (no admin rights needed), falling back to a directory symlink. `None` if not possible.
fn make_dir_link(target: &Path, link: &Path) -> Option<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).ok()
    }
    #[cfg(windows)]
    {
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .ok()?;
        if status.success() && fs::symlink_metadata(link).is_ok() {
            return Some(());
        }
        std::os::windows::fs::symlink_dir(target, link).ok()
    }
}

fn make_file_link(target: &Path, link: &Path) -> Option<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).ok()
    }
    #[cfg(windows)]
    {
        // Needs developer mode or admin rights: skipped when not allowed.
        std::os::windows::fs::symlink_file(target, link).ok()
    }
}

#[tokio::test]
async fn directory_link_escape_is_blocked() {
    let fx = Fixture::new(FolderAccess::ReadWrite);
    if make_dir_link(&fx.outside, &fx.root.join("link")).is_none() {
        eprintln!("skipping: cannot create a directory link on this system");
        return;
    }
    let ctx = fx.ctx();
    let b = &fx.backend;
    assert_eq!(code(b.read(&ctx, "link/secret.txt", 100).await), "path_escapes_root");
    assert_eq!(code(b.list(&ctx, "link").await), "path_escapes_root");
    assert_eq!(code(b.stat(&ctx, "link/secret.txt").await), "path_escapes_root");
    assert_eq!(code(b.write(&ctx, "link/new.txt", b"pwned", &NEW).await), "path_escapes_root");
    assert_eq!(code(b.write(&ctx, "link/deep/new.txt", b"pwned", &PARENTS).await), "path_escapes_root");
    assert_eq!(code(b.mkdir(&ctx, "link/sub", true).await), "path_escapes_root");
    assert_eq!(code(b.rename(&ctx, "link/secret.txt", "stolen.txt", false).await), "path_escapes_root");
    let search = FileSearchQuery { path: "link".into(), query: "secret".into(), content: false, max_results: 10 };
    assert_eq!(code(b.search(&ctx, &search).await), "path_escapes_root");
    assert!(!fx.outside.join("new.txt").exists());
    assert!(!fx.outside.join("deep").exists());
    assert!(!fx.outside.join("sub").exists());
    // the link is hidden from listings and never followed by searches
    let entries = b.list(&ctx, "").await.unwrap();
    assert!(entries.iter().all(|e| e.name != "link"), "{entries:?}");
    let root_search = FileSearchQuery { path: String::new(), query: "secret".into(), content: true, max_results: 10 };
    assert!(b.search(&ctx, &root_search).await.unwrap().is_empty());
    // deleting the link removes the link only
    b.delete(&ctx, "link", false).await.unwrap();
    assert!(!fx.root.join("link").exists());
    assert_eq!(fs::read_to_string(fx.outside.join("secret.txt")).unwrap(), "top secret");
}

#[tokio::test]
async fn file_link_escape_is_blocked() {
    let fx = Fixture::new(FolderAccess::ReadWrite);
    if make_file_link(&fx.outside.join("secret.txt"), &fx.root.join("innocent.txt")).is_none() {
        eprintln!("skipping: cannot create a file symlink on this system");
        return;
    }
    let ctx = fx.ctx();
    assert_eq!(code(fx.backend.read(&ctx, "innocent.txt", 100).await), "path_escapes_root");
    assert_eq!(code(fx.backend.write(&ctx, "innocent.txt", b"x", &OVERWRITE).await), "path_escapes_root");
    assert_eq!(fs::read_to_string(fx.outside.join("secret.txt")).unwrap(), "top secret");
}

#[tokio::test]
async fn overwriting_an_in_root_link_writes_through_it() {
    let fx = Fixture::new(FolderAccess::ReadWrite);
    fs::create_dir_all(fx.root.join("shared")).unwrap();
    fs::write(fx.root.join("shared/notes.txt"), "v1").unwrap();
    if make_file_link(&fx.root.join("shared/notes.txt"), &fx.root.join("notes.txt")).is_none() {
        eprintln!("skipping: cannot create a file symlink on this system");
        return;
    }
    let ctx = fx.ctx();
    fx.backend.write(&ctx, "notes.txt", b"v2", &OVERWRITE).await.unwrap();
    assert_eq!(fs::read_to_string(fx.root.join("shared/notes.txt")).unwrap(), "v2", "the target is updated");
    assert!(fs::symlink_metadata(fx.root.join("notes.txt")).unwrap().file_type().is_symlink(), "the link stays");
}

#[cfg(unix)]
#[tokio::test]
async fn new_files_get_the_usual_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fixture::new(FolderAccess::ReadWrite);
    fx.backend.write(&fx.ctx(), "new.txt", b"x", &NEW).await.unwrap();
    let mode = fs::metadata(fx.root.join("new.txt")).unwrap().permissions().mode() & 0o777;
    assert_ne!(mode, 0o600, "not the private mode of temporary files");
    assert_eq!(mode & 0o400, 0o400);
}

#[tokio::test]
async fn dangling_link_is_refused() {
    let fx = Fixture::new(FolderAccess::ReadWrite);
    let target = fx.outside.join("will-be-created.txt");
    if make_file_link(&target, &fx.root.join("dangling.txt")).is_none() {
        eprintln!("skipping: cannot create a file symlink on this system");
        return;
    }
    let ctx = fx.ctx();
    assert_eq!(code(fx.backend.write(&ctx, "dangling.txt", b"x", &OVERWRITE).await), "path_escapes_root");
    assert!(!target.exists());
}

#[tokio::test]
async fn dangling_directory_link_is_refused() {
    let fx = Fixture::new(FolderAccess::ReadWrite);
    let target = fx.outside.join("not-yet");
    if make_dir_link(&target, &fx.root.join("portal")).is_none()
        || fs::symlink_metadata(fx.root.join("portal")).is_err()
    {
        eprintln!("skipping: cannot create a dangling directory link on this system");
        return;
    }
    let ctx = fx.ctx();
    assert_eq!(code(fx.backend.write(&ctx, "portal/x.txt", b"x", &PARENTS).await), "path_escapes_root");
    assert_eq!(code(fx.backend.mkdir(&ctx, "portal/sub", true).await), "path_escapes_root");
    assert!(!target.exists(), "nothing may be created through the link");
}

#[tokio::test]
async fn internal_links_work() {
    let fx = Fixture::new(FolderAccess::ReadWrite);
    fs::create_dir(fx.root.join("real")).unwrap();
    fs::write(fx.root.join("real/a.txt"), "inside").unwrap();
    if make_dir_link(&fx.root.join("real"), &fx.root.join("alias")).is_none() {
        eprintln!("skipping: cannot create a directory link on this system");
        return;
    }
    let ctx = fx.ctx();
    let bytes = fx.backend.read(&ctx, "alias/a.txt", 100).await.unwrap();
    assert_eq!(bytes.data, b"inside");
    assert!(fx.backend.list(&ctx, "").await.unwrap().iter().any(|e| e.name == "alias" && e.kind == FileKind::Dir));
}

#[tokio::test]
async fn write_read_stat_list() {
    let fx = Fixture::new(FolderAccess::ReadWrite);
    let ctx = fx.ctx();
    let b = &fx.backend;

    let e = b.write(&ctx, "notes/today.md", b"# Ciao", &PARENTS).await.unwrap();
    assert_eq!(e.path, "notes/today.md");
    assert_eq!(e.name, "today.md");
    assert_eq!(e.kind, FileKind::File);
    assert_eq!(e.size, Some(6));
    assert!(e.modified.is_some());
    assert_eq!(e.mime.as_deref(), Some("text/markdown"));
    assert_eq!(fs::read_to_string(fx.root.join("notes/today.md")).unwrap(), "# Ciao");

    // no overwrite unless asked; parent must exist unless asked
    assert_eq!(code(b.write(&ctx, "notes/today.md", b"x", &NEW).await), "already_exists");
    assert_eq!(code(b.write(&ctx, "missing/x.txt", b"x", &NEW).await), "not_found");
    assert_eq!(code(b.write(&ctx, "notes", b"x", &OVERWRITE).await), "already_exists");
    assert_eq!(code(b.write(&ctx, "", b"x", &OVERWRITE).await), "invalid_input");
    let e = b.write(&ctx, "notes\\today.md", b"# Ciao mondo", &OVERWRITE).await.unwrap();
    assert_eq!(e.size, Some(12));
    // no temp files left behind
    let names: Vec<_> = fs::read_dir(fx.root.join("notes")).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names.len(), 1, "{names:?}");

    let r = b.read(&ctx, "./notes//today.md", 1000).await.unwrap();
    assert_eq!(r.data, b"# Ciao mondo");
    assert!(!r.truncated);
    let r = b.read(&ctx, "notes/today.md", 4).await.unwrap();
    assert_eq!(r.data, b"# Ci");
    assert!(r.truncated);
    assert_eq!(r.entry.size, Some(12));
    assert_eq!(code(b.read(&ctx, "notes", 10).await), "invalid_input");
    assert_eq!(code(b.read(&ctx, "nope.txt", 10).await), "not_found");

    assert!(b.stat(&ctx, "nope.txt").await.unwrap().is_none());
    assert_eq!(b.stat(&ctx, "notes").await.unwrap().unwrap().kind, FileKind::Dir);
    let root = b.stat(&ctx, "").await.unwrap().unwrap();
    assert_eq!((root.path.as_str(), root.name.as_str(), root.kind), ("", "Test", FileKind::Dir));

    b.write(&ctx, "b.txt", b"b", &NEW).await.unwrap();
    b.write(&ctx, "A.txt", b"a", &NEW).await.unwrap();
    b.mkdir(&ctx, "zeta", false).await.unwrap();
    let list = b.list(&ctx, "").await.unwrap();
    let names: Vec<_> = list.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["notes", "zeta", "A.txt", "b.txt"]);
    assert!(list[0].size.is_none() && list[0].mime.is_none());
    assert_eq!(code(b.list(&ctx, "b.txt").await), "invalid_input");
    assert_eq!(code(b.list(&ctx, "missing").await), "not_found");
}

#[tokio::test]
async fn binary_and_encodings() {
    let fx = Fixture::new(FolderAccess::ReadWrite);
    let ctx = fx.ctx();
    let png = [0x89u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0x0D];
    fs::write(fx.root.join("img.png"), png).unwrap();
    let r = fx.backend.read(&ctx, "img.png", 1024).await.unwrap();
    assert_eq!(r.data, png, "binary data untouched");
    assert_eq!(r.entry.mime.as_deref(), Some("image/png"));

    let mut utf16 = vec![0xFF, 0xFE];
    for u in "Perché sì".encode_utf16() {
        utf16.extend_from_slice(&u.to_le_bytes());
    }
    fs::write(fx.root.join("win.txt"), utf16).unwrap();
    let r = fx.backend.read(&ctx, "win.txt", 1024).await.unwrap();
    assert_eq!(String::from_utf8(r.data).unwrap(), "Perché sì");

    let (latin, _, _) = encoding_rs::WINDOWS_1252.encode("Perché la città è così bella? Perché sì, però.");
    fs::write(fx.root.join("latin.txt"), latin.as_ref()).unwrap();
    let r = fx.backend.read(&ctx, "latin.txt", 1024).await.unwrap();
    assert_eq!(String::from_utf8(r.data).unwrap(), "Perché la città è così bella? Perché sì, però.");
}

#[tokio::test]
async fn mkdir_rename_delete() {
    let fx = Fixture::new(FolderAccess::ReadWrite);
    let ctx = fx.ctx();
    let b = &fx.backend;

    let d = b.mkdir(&ctx, "a/b/c", true).await.unwrap();
    assert_eq!((d.path.as_str(), d.kind), ("a/b/c", FileKind::Dir));
    assert!(b.mkdir(&ctx, "a/b/c", true).await.is_ok(), "mkdir -p is idempotent");
    assert_eq!(code(b.mkdir(&ctx, "a/b/c", false).await), "already_exists");
    assert_eq!(code(b.mkdir(&ctx, "x/y", false).await), "not_found");
    assert_eq!(code(b.mkdir(&ctx, "", true).await), "invalid_input");

    b.write(&ctx, "a/one.txt", b"1", &NEW).await.unwrap();
    b.write(&ctx, "a/two.txt", b"2", &NEW).await.unwrap();
    assert_eq!(code(b.rename(&ctx, "a/one.txt", "a/two.txt", false).await), "already_exists");
    let moved = b.rename(&ctx, "a/one.txt", "a/b/uno.txt", false).await.unwrap();
    assert_eq!(moved.path, "a/b/uno.txt");
    assert!(!fx.root.join("a/one.txt").exists());
    let replaced = b.rename(&ctx, "a/b/uno.txt", "a/two.txt", true).await.unwrap();
    assert_eq!(replaced.size, Some(1));
    assert_eq!(fs::read_to_string(fx.root.join("a/two.txt")).unwrap(), "1");
    assert_eq!(code(b.rename(&ctx, "a", "a/b/inside", false).await), "invalid_input");
    assert_eq!(code(b.rename(&ctx, "missing", "x", false).await), "not_found");
    assert_eq!(code(b.rename(&ctx, "a/two.txt", "nowhere/two.txt", false).await), "not_found");
    assert_eq!(code(b.rename(&ctx, "a/two.txt", "a/b", true).await), "already_exists");
    assert_eq!(code(b.rename(&ctx, "", "x", false).await), "invalid_input");
    // case-only rename works even on case-insensitive file systems
    let cased = b.rename(&ctx, "a/two.txt", "a/Two.txt", false).await.unwrap();
    assert_eq!(cased.name, "Two.txt");
    let dir_moved = b.rename(&ctx, "a/b", "b-moved", false).await.unwrap();
    assert_eq!(dir_moved.kind, FileKind::Dir);
    assert!(fx.root.join("b-moved/c").is_dir());

    assert_eq!(code(b.delete(&ctx, "b-moved", false).await), "invalid_input");
    b.delete(&ctx, "b-moved/c", false).await.unwrap();
    b.delete(&ctx, "b-moved", true).await.unwrap();
    assert!(!fx.root.join("b-moved").exists());
    b.delete(&ctx, "a/Two.txt", false).await.unwrap();
    assert_eq!(code(b.delete(&ctx, "a/Two.txt", false).await), "not_found");
    assert_eq!(code(b.delete(&ctx, "", true).await), "invalid_input");
    assert!(fx.root.exists());
}

#[tokio::test]
async fn search_by_name_and_content() {
    let fx = Fixture::new(FolderAccess::ReadWrite);
    let ctx = fx.ctx();
    let b = &fx.backend;
    for (p, content) in [
        ("Report-2026.pdf", "%PDF"),
        ("docs/report-2025.docx", "x"),
        ("docs/notes.txt", "riga uno\nla fattura NUMERO 42 è pagata\nfine"),
        ("docs/deep/more/budget.csv", "a,b\n1,2"),
        ("other/readme.md", "nothing here"),
    ] {
        b.write(&ctx, p, content.as_bytes(), &PARENTS).await.unwrap();
    }
    fs::write(fx.root.join("docs/blob.bin"), [0u8, 1, 2, b'f', b'a', b't', b't', b'u', b'r', b'a']).unwrap();

    let q = |query: &str, content: bool, path: &str, max: u32| FileSearchQuery {
        path: path.into(),
        query: query.into(),
        content,
        max_results: max,
    };
    let hits = b.search(&ctx, &q("report", false, "", 0)).await.unwrap();
    let mut paths: Vec<_> = hits.iter().map(|h| h.entry.path.clone()).collect();
    paths.sort();
    assert_eq!(paths, ["Report-2026.pdf", "docs/report-2025.docx"]);

    let hits = b.search(&ctx, &q("*.csv", false, "", 0)).await.unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].entry.path, "docs/deep/more/budget.csv");

    let hits = b.search(&ctx, &q("fattura numero", true, "", 0)).await.unwrap();
    assert_eq!(hits.len(), 1, "binary files are skipped: {hits:?}");
    assert_eq!(hits[0].entry.path, "docs/notes.txt");
    assert_eq!(hits[0].line, Some(2));
    assert_eq!(hits[0].snippet.as_deref(), Some("la fattura NUMERO 42 è pagata"));

    // scoped to a subdirectory and capped
    let hits = b.search(&ctx, &q("e", false, "docs", 2)).await.unwrap();
    assert_eq!(hits.len(), 2);
    assert!(hits.iter().all(|h| h.entry.path.starts_with("docs/")));
    assert_eq!(code(b.search(&ctx, &q("", false, "", 0)).await), "invalid_input");
    assert_eq!(code(b.search(&ctx, &q("x", false, "docs/notes.txt", 0)).await), "invalid_input");
}

#[tokio::test]
async fn read_only_folder_refuses_writes() {
    let fx = Fixture::new(FolderAccess::Read);
    fs::write(fx.root.join("keep.txt"), "keep").unwrap();
    let ctx = fx.ctx();
    let b = &fx.backend;
    assert_eq!(code(b.write(&ctx, "new.txt", b"x", &NEW).await), "read_only");
    assert_eq!(code(b.mkdir(&ctx, "d", false).await), "read_only");
    assert_eq!(code(b.rename(&ctx, "keep.txt", "moved.txt", false).await), "read_only");
    assert_eq!(code(b.delete(&ctx, "keep.txt", false).await), "read_only");
    assert_eq!(b.read(&ctx, "keep.txt", 10).await.unwrap().data, b"keep");
    assert!(fx.root.join("keep.txt").exists() && !fx.root.join("new.txt").exists());
}

#[tokio::test]
async fn connection_test_and_bad_roots() {
    let fx = Fixture::new(FolderAccess::ReadWrite);
    fs::write(fx.root.join("a.txt"), "a").unwrap();
    let report = fx.backend.test_connection(&fx.ctx()).await.unwrap();
    assert_eq!(report.message, "Cartella raggiungibile");
    assert!(report.details.iter().any(|d| d.contains("1 elementi")), "{:?}", report.details);

    let missing = local_folder(&fx.root.join("missing"), FolderAccess::ReadWrite);
    let ctx = StorageCtx { folder: &missing, secret: None, secret_sink: &NoopSecretSink };
    assert_eq!(code(fx.backend.test_connection(&ctx).await), "not_found");

    let relative = common::folder(FolderConfig::Local(LocalConfig { path: "relative/dir".into() }), FolderAccess::Read);
    let ctx = StorageCtx { folder: &relative, secret: None, secret_sink: &NoopSecretSink };
    assert_eq!(code(fx.backend.list(&ctx, "").await), "invalid_input");

    let file_root = local_folder(&fx.root.join("a.txt"), FolderAccess::Read);
    let ctx = StorageCtx { folder: &file_root, secret: None, secret_sink: &NoopSecretSink };
    assert_eq!(code(fx.backend.list(&ctx, "").await), "invalid_input");
}
