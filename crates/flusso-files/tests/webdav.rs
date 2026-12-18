//! WebDAV backend against an in-process mock server (wiremock). A live Nextcloud is not used.

mod common;

use base64::Engine as _;
use flusso_core::backend::{FileKind, FileSearchQuery, NoopSecretSink, StorageBackend, StorageCtx, WriteOptions};
use flusso_core::models::{Folder, FolderAccess, FolderConfig, WebdavConfig};
use flusso_files::FilesBackend;
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const BASE: &str = "/remote.php/dav/files/mario/Docs";

fn dav_folder(server: &MockServer, access: FolderAccess) -> Folder {
    common::folder(
        FolderConfig::Webdav(WebdavConfig {
            // The server URL only: the Nextcloud endpoint is derived from the username.
            base_url: server.uri(),
            username: "mario".into(),
            root_path: "/Docs".into(),
        }),
        access,
    )
}

fn auth() -> String {
    format!("Basic {}", base64::engine::general_purpose::STANDARD.encode("mario:app-pass"))
}

fn ctx(folder: &Folder) -> StorageCtx<'_> {
    StorageCtx { folder, secret: Some("app-pass"), secret_sink: &NoopSecretSink }
}

fn response(href: &str, dir: bool, size: Option<u64>) -> String {
    let rt = if dir { "<d:resourcetype><d:collection/></d:resourcetype>" } else { "<d:resourcetype/>" };
    let len = size.map(|s| format!("<d:getcontentlength>{s}</d:getcontentlength>")).unwrap_or_default();
    format!(
        "<d:response><d:href>{href}</d:href><d:propstat><d:prop>{rt}{len}\
         <d:getlastmodified>Tue, 15 Dec 2026 10:00:00 GMT</d:getlastmodified></d:prop>\
         <d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"
    )
}

fn multistatus(responses: &[String]) -> ResponseTemplate {
    let body = format!(
        "<?xml version=\"1.0\"?><d:multistatus xmlns:d=\"DAV:\" xmlns:oc=\"http://owncloud.org/ns\">{}</d:multistatus>",
        responses.concat()
    );
    ResponseTemplate::new(207).set_body_raw(body, "application/xml; charset=utf-8")
}

async fn mock_propfind(server: &MockServer, url_path: &str, depth: &str, template: ResponseTemplate) {
    Mock::given(method("PROPFIND"))
        .and(path(url_path))
        .and(header("depth", depth))
        .and(header("authorization", auth().as_str()))
        .respond_with(template)
        .mount(server)
        .await;
}

#[tokio::test]
async fn list_parses_and_sorts() {
    let server = MockServer::start().await;
    mock_propfind(
        &server,
        &format!("{BASE}/Progetti/"),
        "1",
        multistatus(&[
            response(&format!("{BASE}/Progetti/"), true, None),
            response(&format!("{BASE}/Progetti/z%20file.txt"), false, Some(10)),
            response(&format!("http://cloud.example{BASE}/Progetti/Citt%C3%A0/"), true, None),
            response(&format!("{BASE}/Progetti/a.pdf"), false, Some(2048)),
            response("/some/other/place/x", false, Some(1)),
        ]),
    )
    .await;
    let folder = dav_folder(&server, FolderAccess::Read);
    let entries = FilesBackend::new().list(&ctx(&folder), "Progetti").await.unwrap();
    let summary: Vec<_> = entries.iter().map(|e| (e.path.as_str(), e.kind, e.size)).collect();
    assert_eq!(
        summary,
        [
            ("Progetti/Città", FileKind::Dir, None),
            ("Progetti/a.pdf", FileKind::File, Some(2048)),
            ("Progetti/z file.txt", FileKind::File, Some(10)),
        ]
    );
    assert_eq!(entries[1].mime.as_deref(), Some("application/pdf"));
    assert_eq!(entries[1].modified.unwrap().to_rfc3339(), "2026-12-15T10:00:00+00:00");
}

#[tokio::test]
async fn error_mapping() {
    let server = MockServer::start().await;
    let folder = dav_folder(&server, FolderAccess::ReadWrite);
    let b = FilesBackend::new();
    Mock::given(method("PROPFIND"))
        .and(path(format!("{BASE}/locked.txt")))
        .respond_with(multistatus(&[response(&format!("{BASE}/locked.txt"), false, Some(3))]))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path(format!("{BASE}/locked.txt")))
        .respond_with(ResponseTemplate::new(423).set_body_string(
            r#"<d:error xmlns:d="DAV:" xmlns:s="http://sabredav.org/ns"><s:message>"locked.txt" is locked</s:message></d:error>"#,
        ))
        .mount(&server)
        .await;
    let opts = WriteOptions { overwrite: true, create_parents: false };
    let err = b.write(&ctx(&folder), "locked.txt", b"x", &opts).await.unwrap_err();
    assert_eq!(err.code(), "permission_denied");

    Mock::given(method("PROPFIND"))
        .and(path(format!("{BASE}/full.bin")))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path(format!("{BASE}/full.bin")))
        .respond_with(ResponseTemplate::new(507))
        .mount(&server)
        .await;
    let err = b
        .write(&ctx(&folder), "full.bin", b"x", &WriteOptions { overwrite: false, create_parents: false })
        .await
        .unwrap_err();
    assert_eq!(err.code(), "too_large");

    Mock::given(method("PROPFIND"))
        .and(path(format!("{BASE}/denied/")))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    assert_eq!(b.list(&ctx(&folder), "denied").await.unwrap_err().code(), "auth_failed");

    Mock::given(method("PROPFIND"))
        .and(path(format!("{BASE}/moved/")))
        .respond_with(ResponseTemplate::new(301).insert_header("location", "https://elsewhere.example/dav/"))
        .mount(&server)
        .await;
    let err = b.list(&ctx(&folder), "moved").await.unwrap_err();
    assert_eq!(err.code(), "invalid_input");
    assert!(err.to_string().contains("elsewhere.example"));

    Mock::given(method("PROPFIND"))
        .and(path(format!("{BASE}/gone/")))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    assert_eq!(b.list(&ctx(&folder), "gone").await.unwrap_err().code(), "not_found");
    Mock::given(method("PROPFIND"))
        .and(path(format!("{BASE}/busy/")))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    assert!(b.list(&ctx(&folder), "busy").await.unwrap_err().is_transient());

    // credentials and path safety are checked before any request
    let no_secret = StorageCtx { folder: &folder, secret: None, secret_sink: &NoopSecretSink };
    assert_eq!(b.list(&no_secret, "").await.unwrap_err().code(), "secret");
    assert_eq!(b.list(&ctx(&folder), "../x").await.unwrap_err().code(), "path_escapes_root");
}

#[tokio::test]
async fn read_uses_range_and_reports_truncation() {
    let server = MockServer::start().await;
    mock_propfind(
        &server,
        &format!("{BASE}/big.txt"),
        "0",
        multistatus(&[response(&format!("{BASE}/big.txt"), false, Some(26))]),
    )
    .await;
    Mock::given(method("GET"))
        .and(path(format!("{BASE}/big.txt")))
        .and(header("range", "bytes=0-9"))
        .respond_with(ResponseTemplate::new(206).set_body_bytes(b"abcdefghij".to_vec()))
        .mount(&server)
        .await;
    let folder = dav_folder(&server, FolderAccess::Read);
    let r = FilesBackend::new().read(&ctx(&folder), "big.txt", 10).await.unwrap();
    assert_eq!(r.data, b"abcdefghij");
    assert!(r.truncated);
    assert_eq!(r.entry.size, Some(26));
}

#[tokio::test]
async fn write_creates_parents_without_clobbering() {
    let server = MockServer::start().await;
    // the file and its parent do not exist yet; after the PUT the file exists
    Mock::given(method("PROPFIND"))
        .and(path(format!("{BASE}/new/a.txt")))
        .respond_with(ResponseTemplate::new(404))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("PROPFIND"))
        .and(path(format!("{BASE}/new")))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    Mock::given(method("MKCOL"))
        .and(path(format!("{BASE}/new/")))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path(format!("{BASE}/new/a.txt")))
        .and(header("if-none-match", "*"))
        .and(header("authorization", auth().as_str()))
        .and(body_string_contains("ciao"))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PROPFIND"))
        .and(path(format!("{BASE}/new/a.txt")))
        .respond_with(multistatus(&[response(&format!("{BASE}/new/a.txt"), false, Some(4))]))
        .mount(&server)
        .await;
    let folder = dav_folder(&server, FolderAccess::ReadWrite);
    let opts = WriteOptions { overwrite: false, create_parents: true };
    let e = FilesBackend::new().write(&ctx(&folder), "new/a.txt", b"ciao", &opts).await.unwrap();
    assert_eq!((e.path.as_str(), e.size), ("new/a.txt", Some(4)));
    // now it exists: writing again without overwrite is refused before any PUT
    let err = FilesBackend::new().write(&ctx(&folder), "new/a.txt", b"x", &opts).await.unwrap_err();
    assert_eq!(err.code(), "already_exists");
}

#[tokio::test]
async fn mkdir_move_delete() {
    let server = MockServer::start().await;
    let b = FilesBackend::new();
    let folder = dav_folder(&server, FolderAccess::ReadWrite);

    Mock::given(method("PROPFIND"))
        .and(path(format!("{BASE}/dir")))
        .respond_with(ResponseTemplate::new(404))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("MKCOL"))
        .and(path(format!("{BASE}/dir/")))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PROPFIND"))
        .and(path(format!("{BASE}/dir")))
        .respond_with(multistatus(&[response(&format!("{BASE}/dir/"), true, None)]))
        .mount(&server)
        .await;
    let d = b.mkdir(&ctx(&folder), "dir", false).await.unwrap();
    assert_eq!(d.kind, FileKind::Dir);
    assert_eq!(b.mkdir(&ctx(&folder), "dir", false).await.unwrap_err().code(), "already_exists");

    Mock::given(method("PROPFIND"))
        .and(path(format!("{BASE}/a%20b.txt")))
        .respond_with(multistatus(&[response(&format!("{BASE}/a%20b.txt"), false, Some(1))]))
        .mount(&server)
        .await;
    Mock::given(method("PROPFIND"))
        .and(path(format!("{BASE}/dir/c%23.txt")))
        .respond_with(ResponseTemplate::new(404))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("MOVE"))
        .and(path(format!("{BASE}/a%20b.txt")))
        .and(header("destination", format!("{}{BASE}/dir/c%23.txt", server.uri()).as_str()))
        .and(header("overwrite", "F"))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PROPFIND"))
        .and(path(format!("{BASE}/dir/c%23.txt")))
        .respond_with(multistatus(&[response(&format!("{BASE}/dir/c%23.txt"), false, Some(1))]))
        .mount(&server)
        .await;
    let moved = b.rename(&ctx(&folder), "a b.txt", "dir/c#.txt", false).await.unwrap();
    assert_eq!(moved.path, "dir/c#.txt");

    // non-empty directory needs recursive
    Mock::given(method("PROPFIND"))
        .and(path(format!("{BASE}/dir/")))
        .and(header("depth", "1"))
        .respond_with(multistatus(&[
            response(&format!("{BASE}/dir/"), true, None),
            response(&format!("{BASE}/dir/c%23.txt"), false, Some(1)),
        ]))
        .mount(&server)
        .await;
    assert_eq!(b.delete(&ctx(&folder), "dir", false).await.unwrap_err().code(), "invalid_input");
    Mock::given(method("DELETE"))
        .and(path(format!("{BASE}/dir/")))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    b.delete(&ctx(&folder), "dir", true).await.unwrap();
    assert_eq!(b.delete(&ctx(&folder), "", true).await.unwrap_err().code(), "invalid_input");
}

#[tokio::test]
async fn read_only_folder_never_sends_writes() {
    let server = MockServer::start().await;
    Mock::given(method("PUT")).respond_with(ResponseTemplate::new(201)).expect(0).mount(&server).await;
    Mock::given(method("DELETE")).respond_with(ResponseTemplate::new(204)).expect(0).mount(&server).await;
    let folder = dav_folder(&server, FolderAccess::Read);
    let b = FilesBackend::new();
    let opts = WriteOptions { overwrite: true, create_parents: true };
    assert_eq!(b.write(&ctx(&folder), "x.txt", b"x", &opts).await.unwrap_err().code(), "read_only");
    assert_eq!(b.delete(&ctx(&folder), "x.txt", true).await.unwrap_err().code(), "read_only");
}

#[tokio::test]
async fn name_search_walks_the_tree() {
    let server = MockServer::start().await;
    mock_propfind(
        &server,
        &format!("{BASE}/"),
        "1",
        multistatus(&[
            response(&format!("{BASE}/"), true, None),
            response(&format!("{BASE}/Fatture/"), true, None),
            response(&format!("{BASE}/fattura-1.pdf"), false, Some(1)),
        ]),
    )
    .await;
    mock_propfind(
        &server,
        &format!("{BASE}/Fatture/"),
        "1",
        multistatus(&[
            response(&format!("{BASE}/Fatture/"), true, None),
            response(&format!("{BASE}/Fatture/fattura-2.pdf"), false, Some(1)),
            response(&format!("{BASE}/Fatture/note.txt"), false, Some(1)),
        ]),
    )
    .await;
    let folder = dav_folder(&server, FolderAccess::Read);
    let q = FileSearchQuery { path: String::new(), query: "fattur*.pdf".into(), content: false, max_results: 0 };
    let hits = FilesBackend::new().search(&ctx(&folder), &q).await.unwrap();
    let paths: Vec<_> = hits.iter().map(|h| h.entry.path.as_str()).collect();
    assert_eq!(paths, ["fattura-1.pdf", "Fatture/fattura-2.pdf"]);
}

#[tokio::test]
async fn connection_test_reports_quota() {
    let server = MockServer::start().await;
    let body = format!(
        "<?xml version=\"1.0\"?><d:multistatus xmlns:d=\"DAV:\"><d:response><d:href>{BASE}/</d:href><d:propstat><d:prop>\
         <d:resourcetype><d:collection/></d:resourcetype><d:quota-available-bytes>1073741824</d:quota-available-bytes>\
         <d:quota-used-bytes>2048</d:quota-used-bytes></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"
    );
    mock_propfind(&server, &format!("{BASE}/"), "0", ResponseTemplate::new(207).set_body_raw(body, "application/xml"))
        .await;
    let folder = dav_folder(&server, FolderAccess::Read);
    let report = FilesBackend::new().test_connection(&ctx(&folder)).await.unwrap();
    assert_eq!(report.message, "Connessione WebDAV riuscita");
    assert!(report.details.iter().any(|d| d == "Spazio libero: 1,0 GB"), "{:?}", report.details);
    assert!(report.details.iter().any(|d| d == "Percorso: /remote.php/dav/files/mario/Docs"), "{:?}", report.details);
}

#[tokio::test]
async fn case_only_rename_never_replaces_a_different_directory() {
    let server = MockServer::start().await;
    // case-sensitive server: "reports" (file) and "Reports" (folder) are two items
    mock_propfind(
        &server,
        &format!("{BASE}/reports"),
        "0",
        multistatus(&[response(&format!("{BASE}/reports"), false, Some(3))]),
    )
    .await;
    mock_propfind(
        &server,
        &format!("{BASE}/Reports"),
        "0",
        multistatus(&[response(&format!("{BASE}/Reports/"), true, None)]),
    )
    .await;
    Mock::given(method("MOVE")).respond_with(ResponseTemplate::new(201)).expect(0).mount(&server).await;
    let folder = dav_folder(&server, FolderAccess::ReadWrite);
    let err = FilesBackend::new().rename(&ctx(&folder), "reports", "Reports", true).await.unwrap_err();
    assert_eq!(err.code(), "already_exists", "{err}");
}
