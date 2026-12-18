//! Google Drive backend and OAuth flow against an in-process mock server (wiremock).
//! Live Google APIs are not used.

mod common;

use std::time::Duration;

use base64::Engine as _;
use flusso_core::backend::{FileKind, FileSearchQuery, NoopSecretSink, StorageBackend, StorageCtx, WriteOptions};
use flusso_core::models::{Folder, FolderAccess, FolderConfig, GdriveConfig};
use flusso_files::{FilesBackend, GdriveEndpoints, GdriveSecret, OAuthFlows};
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use wiremock::matchers::{body_string_contains, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const FOLDER: &str = "application/vnd.google-apps.folder";

fn drive_folder(access: FolderAccess) -> Folder {
    common::folder(
        FolderConfig::Gdrive(GdriveConfig {
            client_id: "cid".into(),
            root_folder_id: "root".into(),
            account_email: None,
        }),
        access,
    )
}

fn secret(access_token: Option<&str>, valid_for_secs: i64) -> String {
    GdriveSecret {
        client_secret: "csecret".into(),
        refresh_token: "RT".into(),
        access_token: access_token.map(str::to_owned),
        expiry: Some(flusso_core::now() + chrono::Duration::seconds(valid_for_secs)),
        scope: None,
    }
    .to_json()
    .unwrap()
}

fn backend(server: &MockServer) -> FilesBackend {
    FilesBackend::with_gdrive_endpoints(GdriveEndpoints::with_base(&server.uri()))
}

fn file(id: &str, name: &str, mime: &str, parents: &[&str]) -> serde_json::Value {
    json!({
        "id": id, "name": name, "mimeType": mime, "parents": parents,
        "modifiedTime": "2026-12-01T09:00:00.000Z", "createdTime": "2026-11-01T09:00:00.000Z",
        "size": if mime == FOLDER || mime.starts_with("application/vnd.google-apps") { serde_json::Value::Null } else { json!("100") }
    })
}

fn files(list: Vec<serde_json::Value>) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({ "files": list }))
}

async fn mock_root(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/drive/v3/files/root"))
        .respond_with(ResponseTemplate::new(200).set_body_json(file("ROOT", "Il mio Drive", FOLDER, &[])))
        .mount(server)
        .await;
}

async fn mock_child(server: &MockServer, parent: &str, name: &str, found: Vec<serde_json::Value>) {
    Mock::given(method("GET"))
        .and(path("/drive/v3/files"))
        .and(query_param("q", format!("'{parent}' in parents and name = '{name}' and trashed = false").as_str()))
        .respond_with(files(found))
        .mount(server)
        .await;
}

#[tokio::test]
async fn refreshes_expired_token_and_lists() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .and(body_string_contains("grant_type=refresh_token"))
        .and(body_string_contains("refresh_token=RT"))
        .and(body_string_contains("client_id=cid"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"access_token": "fresh", "expires_in": 3599, "token_type": "Bearer"})),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/drive/v3/files/root"))
        .and(header("authorization", "Bearer fresh"))
        .respond_with(ResponseTemplate::new(200).set_body_json(file("ROOT", "Il mio Drive", FOLDER, &[])))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/drive/v3/files"))
        .and(query_param("q", "'ROOT' in parents and trashed = false"))
        .and(query_param("supportsAllDrives", "true"))
        .and(header("authorization", "Bearer fresh"))
        .respond_with(files(vec![
            file("F1", "zeta.txt", "text/plain", &["ROOT"]),
            file("D1", "Progetti", FOLDER, &["ROOT"]),
            file("G1", "Appunti", "application/vnd.google-apps.document", &["ROOT"]),
            file("X1", "a/b", "text/plain", &["ROOT"]),
        ]))
        .mount(&server)
        .await;

    let folder = drive_folder(FolderAccess::Read);
    let sink = common::RecordingSink::default();
    let raw = secret(Some("expired"), -10);
    let ctx = StorageCtx { folder: &folder, secret: Some(&raw), secret_sink: &sink };
    let entries = backend(&server).list(&ctx, "").await.unwrap();
    let summary: Vec<_> = entries.iter().map(|e| (e.path.as_str(), e.kind, e.size)).collect();
    assert_eq!(
        summary,
        [("Progetti", FileKind::Dir, None), ("Appunti", FileKind::File, None), ("zeta.txt", FileKind::File, Some(100))]
    );
    // the refreshed credential was handed to the sink, keeping the refresh token
    let updates = sink.updates();
    assert_eq!(updates.len(), 1);
    let saved = GdriveSecret::parse(&updates[0]).unwrap();
    assert_eq!(saved.access_token.as_deref(), Some("fresh"));
    assert_eq!(saved.refresh_token, "RT");
    assert_eq!(saved.client_secret, "csecret");
    assert!(saved.expiry.unwrap() > flusso_core::now() + chrono::Duration::seconds(3000));
}

#[tokio::test]
async fn retries_once_after_401() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"access_token": "fresh", "expires_in": 3600})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/drive/v3/files/root"))
        .and(header("authorization", "Bearer stale"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/drive/v3/files/root"))
        .and(header("authorization", "Bearer fresh"))
        .respond_with(ResponseTemplate::new(200).set_body_json(file("ROOT", "Il mio Drive", FOLDER, &[])))
        .mount(&server)
        .await;
    let folder = drive_folder(FolderAccess::Read);
    let sink = common::RecordingSink::default();
    let raw = secret(Some("stale"), 3600);
    let ctx = StorageCtx { folder: &folder, secret: Some(&raw), secret_sink: &sink };
    let root = backend(&server).stat(&ctx, "").await.unwrap().unwrap();
    assert_eq!((root.name.as_str(), root.kind), ("Il mio Drive", FileKind::Dir));
    assert_eq!(sink.updates().len(), 1);
}

#[tokio::test]
async fn revoked_refresh_token_is_auth_failure() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(400).set_body_json(
            json!({"error": "invalid_grant", "error_description": "Token has been expired or revoked."}),
        ))
        .mount(&server)
        .await;
    let folder = drive_folder(FolderAccess::Read);
    let raw = secret(None, 0);
    let ctx = StorageCtx { folder: &folder, secret: Some(&raw), secret_sink: &NoopSecretSink };
    let err = backend(&server).list(&ctx, "").await.unwrap_err();
    assert_eq!(err.code(), "auth_failed");
    let missing = StorageCtx { folder: &folder, secret: None, secret_sink: &NoopSecretSink };
    assert_eq!(backend(&server).list(&missing, "").await.unwrap_err().code(), "secret");
    let garbage = StorageCtx { folder: &folder, secret: Some("not json"), secret_sink: &NoopSecretSink };
    assert_eq!(backend(&server).list(&garbage, "").await.unwrap_err().code(), "secret");
}

#[tokio::test]
async fn reads_export_google_docs_and_range_regular_files() {
    let server = MockServer::start().await;
    mock_child(
        &server,
        "root",
        "Appunti",
        vec![file("G1", "Appunti", "application/vnd.google-apps.document", &["ROOT"])],
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/drive/v3/files/G1/export"))
        .and(query_param("mimeType", "text/plain"))
        .respond_with(ResponseTemplate::new(200).set_body_string("testo"))
        .mount(&server)
        .await;
    mock_child(&server, "root", "big.bin", vec![file("B1", "big.bin", "application/octet-stream", &["ROOT"])]).await;
    Mock::given(method("GET"))
        .and(path("/drive/v3/files/B1"))
        .and(query_param("alt", "media"))
        .and(header("range", "bytes=0-9"))
        .respond_with(ResponseTemplate::new(206).set_body_bytes(vec![7u8; 10]))
        .mount(&server)
        .await;
    mock_child(&server, "root", "form", vec![file("Q1", "form", "application/vnd.google-apps.form", &["ROOT"])]).await;
    mock_child(&server, "root", "missing", vec![]).await;

    let folder = drive_folder(FolderAccess::Read);
    let raw = secret(Some("ok"), 3600);
    let ctx = StorageCtx { folder: &folder, secret: Some(&raw), secret_sink: &NoopSecretSink };
    let b = backend(&server);
    let doc = b.read(&ctx, "Appunti", 1000).await.unwrap();
    assert_eq!(doc.data, b"testo");
    assert_eq!(doc.entry.mime.as_deref(), Some("text/plain"));
    assert_eq!(doc.entry.size, Some(5));
    assert!(!doc.truncated);
    let big = b.read(&ctx, "big.bin", 10).await.unwrap();
    assert_eq!(big.data.len(), 10);
    assert!(big.truncated);
    assert_eq!(b.read(&ctx, "form", 10).await.unwrap_err().code(), "unsupported");
    assert_eq!(b.read(&ctx, "missing", 10).await.unwrap_err().code(), "not_found");
    assert!(b.stat(&ctx, "missing").await.unwrap().is_none());
    assert_eq!(b.read(&ctx, "../x", 10).await.unwrap_err().code(), "path_escapes_root");
}

#[tokio::test]
async fn write_creates_or_updates() {
    let server = MockServer::start().await;
    mock_child(&server, "root", "Report", vec![file("R1", "Report", FOLDER, &["ROOT"])]).await;
    mock_child(&server, "R1", "nuovo.txt", vec![]).await;
    mock_child(&server, "R1", "esiste.txt", vec![file("E1", "esiste.txt", "text/plain", &["R1"])]).await;
    Mock::given(method("POST"))
        .and(path("/upload/drive/v3/files"))
        .and(query_param("uploadType", "multipart"))
        .and(body_string_contains("\"name\":\"nuovo.txt\""))
        .and(body_string_contains("\"parents\":[\"R1\"]"))
        .and(body_string_contains("contenuto"))
        .respond_with(ResponseTemplate::new(200).set_body_json(file("N1", "nuovo.txt", "text/plain", &["R1"])))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path("/upload/drive/v3/files/E1"))
        .and(query_param("uploadType", "multipart"))
        .and(body_string_contains("aggiornato"))
        .respond_with(ResponseTemplate::new(200).set_body_json(file("E1", "esiste.txt", "text/plain", &["R1"])))
        .expect(1)
        .mount(&server)
        .await;

    let folder = drive_folder(FolderAccess::ReadWrite);
    let raw = secret(Some("ok"), 3600);
    let ctx = StorageCtx { folder: &folder, secret: Some(&raw), secret_sink: &NoopSecretSink };
    let b = backend(&server);
    let new = WriteOptions { overwrite: false, create_parents: false };
    let e = b.write(&ctx, "Report/nuovo.txt", b"contenuto", &new).await.unwrap();
    assert_eq!((e.path.as_str(), e.name.as_str()), ("Report/nuovo.txt", "nuovo.txt"));
    assert_eq!(b.write(&ctx, "Report/esiste.txt", b"x", &new).await.unwrap_err().code(), "already_exists");
    let over = WriteOptions { overwrite: true, create_parents: false };
    b.write(&ctx, "Report/esiste.txt", b"aggiornato", &over).await.unwrap();

    let ro = drive_folder(FolderAccess::Read);
    let ctx = StorageCtx { folder: &ro, secret: Some(&raw), secret_sink: &NoopSecretSink };
    assert_eq!(b.write(&ctx, "Report/nuovo.txt", b"x", &over).await.unwrap_err().code(), "read_only");
}

#[tokio::test]
async fn large_upload_uses_resumable_session_and_mkdir_creates_parents() {
    let server = MockServer::start().await;
    mock_root(&server).await;
    mock_child(&server, "ROOT", "big.bin", vec![]).await;
    Mock::given(method("POST"))
        .and(path("/upload/drive/v3/files"))
        .and(query_param("uploadType", "resumable"))
        .and(header("x-upload-content-length", "6291456"))
        .and(body_string_contains("\"name\":\"big.bin\""))
        .respond_with(
            ResponseTemplate::new(200).insert_header("location", format!("{}/session/abc", server.uri()).as_str()),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/session/abc"))
        .respond_with(ResponseTemplate::new(200).set_body_json(file(
            "BIG",
            "big.bin",
            "application/octet-stream",
            &["ROOT"],
        )))
        .expect(1)
        .mount(&server)
        .await;
    // mkdir -p "A/B": A exists, B is created inside it
    mock_child(&server, "root", "A", vec![file("A1", "A", FOLDER, &["ROOT"])]).await;
    mock_child(&server, "A1", "B", vec![]).await;
    mock_child(&server, "ROOT", "A", vec![file("A1", "A", FOLDER, &["ROOT"])]).await;
    Mock::given(method("POST"))
        .and(path("/drive/v3/files"))
        .and(body_string_contains("\"mimeType\":\"application/vnd.google-apps.folder\""))
        .and(body_string_contains("\"parents\":[\"A1\"]"))
        .respond_with(ResponseTemplate::new(200).set_body_json(file("B1", "B", FOLDER, &["A1"])))
        .expect(1)
        .mount(&server)
        .await;

    let folder = drive_folder(FolderAccess::ReadWrite);
    let raw = secret(Some("ok"), 3600);
    let ctx = StorageCtx { folder: &folder, secret: Some(&raw), secret_sink: &NoopSecretSink };
    let b = backend(&server);
    let data = vec![1u8; 6 * 1024 * 1024];
    let e = b.write(&ctx, "big.bin", &data, &WriteOptions { overwrite: false, create_parents: false }).await.unwrap();
    assert_eq!((e.path.as_str(), e.size), ("big.bin", Some(100)));
    let d = b.mkdir(&ctx, "A/B", true).await.unwrap();
    assert_eq!((d.path.as_str(), d.kind), ("A/B", FileKind::Dir));
}

#[tokio::test]
async fn move_and_trash() {
    let server = MockServer::start().await;
    mock_root(&server).await;
    mock_child(&server, "root", "a.txt", vec![file("F1", "a.txt", "text/plain", &["ROOT"])]).await;
    mock_child(&server, "root", "Report", vec![file("R1", "Report", FOLDER, &["ROOT"])]).await;
    mock_child(&server, "R1", "b.txt", vec![]).await;
    Mock::given(method("PATCH"))
        .and(path("/drive/v3/files/F1"))
        .and(query_param("addParents", "R1"))
        .and(query_param("removeParents", "ROOT"))
        .and(body_string_contains("\"name\":\"b.txt\""))
        .respond_with(ResponseTemplate::new(200).set_body_json(file("F1", "b.txt", "text/plain", &["R1"])))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/drive/v3/files"))
        .and(query_param("q", "'R1' in parents and trashed = false"))
        .respond_with(files(vec![file("F1", "b.txt", "text/plain", &["R1"])]))
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path("/drive/v3/files/R1"))
        .and(body_string_contains("\"trashed\":true"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "R1"})))
        .expect(1)
        .mount(&server)
        .await;

    let folder = drive_folder(FolderAccess::ReadWrite);
    let raw = secret(Some("ok"), 3600);
    let ctx = StorageCtx { folder: &folder, secret: Some(&raw), secret_sink: &NoopSecretSink };
    let b = backend(&server);
    let moved = b.rename(&ctx, "a.txt", "Report/b.txt", false).await.unwrap();
    assert_eq!(moved.path, "Report/b.txt");
    assert_eq!(b.delete(&ctx, "Report", false).await.unwrap_err().code(), "invalid_input");
    b.delete(&ctx, "Report", true).await.unwrap();
}

async fn mock_children(server: &MockServer, parent: &str, list: Vec<serde_json::Value>) {
    Mock::given(method("GET"))
        .and(path("/drive/v3/files"))
        .and(query_param("q", format!("'{parent}' in parents and trashed = false").as_str()))
        .respond_with(files(list))
        .mount(server)
        .await;
}

#[tokio::test]
async fn search_walks_the_subtree_and_matches_inside_words() {
    let server = MockServer::start().await;
    mock_root(&server).await;
    // nothing outside the configured root is ever queried
    mock_children(
        &server,
        "ROOT",
        vec![file("R1", "Report", FOLDER, &["ROOT"]), file("T1", "fattura.txt", "text/plain", &["ROOT"])],
    )
    .await;
    mock_children(
        &server,
        "R1",
        vec![
            file("H1", "fattura-1.pdf", "application/pdf", &["R1"]),
            file("H2", "Annual_Report.pdf", "application/pdf", &["R1"]),
        ],
    )
    .await;
    let folder = drive_folder(FolderAccess::Read);
    let raw = secret(Some("ok"), 3600);
    let ctx = StorageCtx { folder: &folder, secret: Some(&raw), secret_sink: &NoopSecretSink };
    let b = backend(&server);
    let q = FileSearchQuery { path: String::new(), query: "fattura*.pdf".into(), content: false, max_results: 10 };
    let paths: Vec<_> = b.search(&ctx, &q).await.unwrap().into_iter().map(|h| h.entry.path).collect();
    assert_eq!(paths, ["Report/fattura-1.pdf"]);
    // Drive's `name contains 'port'` would miss these (it matches word prefixes only)
    let q = FileSearchQuery { path: String::new(), query: "port".into(), content: false, max_results: 10 };
    let paths: Vec<_> = b.search(&ctx, &q).await.unwrap().into_iter().map(|h| h.entry.path).collect();
    assert_eq!(paths, ["Report", "Report/Annual_Report.pdf"]);
}

#[tokio::test]
async fn failed_move_does_not_trash_the_destination() {
    let server = MockServer::start().await;
    mock_root(&server).await;
    mock_child(&server, "root", "a.txt", vec![file("F1", "a.txt", "text/plain", &["ROOT"])]).await;
    mock_child(&server, "root", "b.txt", vec![file("F2", "b.txt", "text/plain", &["ROOT"])]).await;
    Mock::given(method("PATCH"))
        .and(path("/drive/v3/files/F1"))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({"error": {"code": 403, "message": "no"}})))
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path("/drive/v3/files/F2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "F2"})))
        .expect(0)
        .mount(&server)
        .await;
    let folder = drive_folder(FolderAccess::ReadWrite);
    let raw = secret(Some("ok"), 3600);
    let ctx = StorageCtx { folder: &folder, secret: Some(&raw), secret_sink: &NoopSecretSink };
    assert!(backend(&server).rename(&ctx, "a.txt", "b.txt", true).await.is_err());
}

#[tokio::test]
async fn connection_test() {
    let server = MockServer::start().await;
    mock_root(&server).await;
    Mock::given(method("GET"))
        .and(path("/drive/v3/about"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "user": {"emailAddress": "mario@example.com"},
            "storageQuota": {"limit": "16106127360", "usage": "5368709120"}
        })))
        .mount(&server)
        .await;
    let folder = drive_folder(FolderAccess::Read);
    let raw = secret(Some("ok"), 3600);
    let ctx = StorageCtx { folder: &folder, secret: Some(&raw), secret_sink: &NoopSecretSink };
    let report = backend(&server).test_connection(&ctx).await.unwrap();
    assert_eq!(report.message, "Google Drive raggiungibile");
    assert_eq!(
        report.details,
        ["Account: mario@example.com", "Cartella radice: Il mio Drive", "Spazio libero: 10,0 GB"]
    );
}

// ---------------------------------------------------------------------------------------------
// OAuth
// ---------------------------------------------------------------------------------------------

fn auth_params(auth_url: &str) -> std::collections::HashMap<String, String> {
    url::Url::parse(auth_url).unwrap().query_pairs().into_owned().collect()
}

/// Simulates the browser being redirected to the loopback listener.
async fn browser_get(redirect_uri: &str, query: &str) -> String {
    let addr = redirect_uri.trim_start_matches("http://");
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let req = format!("GET /?{query} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut out = String::new();
    stream.read_to_string(&mut out).await.unwrap();
    out
}

#[tokio::test]
async fn oauth_flow_completes_with_pkce() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .and(body_string_contains("grant_type=authorization_code"))
        .and(body_string_contains("code=the-code"))
        .and(body_string_contains("code_verifier="))
        .and(body_string_contains("client_secret=csecret"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "AT", "refresh_token": "RT-new", "expires_in": 3599,
            "scope": "https://www.googleapis.com/auth/drive", "token_type": "Bearer"
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/drive/v3/about"))
        .and(header("authorization", "Bearer AT"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"user": {"emailAddress": "mario@example.com"}})))
        .mount(&server)
        .await;

    let flows = OAuthFlows::with_endpoints(GdriveEndpoints::with_base(&server.uri()));
    let start = flows.start("cid", "csecret").await.unwrap();
    assert!(start.auth_url.starts_with(&format!("{}/auth?", server.uri())));
    let params = auth_params(&start.auth_url);
    assert_eq!(params["client_id"], "cid");
    assert_eq!(params["response_type"], "code");
    assert_eq!(params["code_challenge_method"], "S256");
    assert_eq!(params["scope"], flusso_files::GDRIVE_SCOPE);
    assert_eq!(params["access_type"], "offline");
    let redirect = params["redirect_uri"].clone();
    assert!(redirect.starts_with("http://127.0.0.1:"));
    let state = params["state"].clone();

    let waiter = {
        let flows = flows.clone();
        let id = start.flow_id.clone();
        tokio::spawn(async move { flows.complete(&id).await })
    };
    // unrelated paths and a forged state are ignored; the flow keeps waiting
    let page = browser_get(&redirect, "code=evil&state=wrong").await;
    assert!(page.starts_with("HTTP/1.1 400"));
    let page = browser_get(&redirect, &format!("code=the-code&state={state}&scope=x")).await;
    assert!(page.starts_with("HTTP/1.1 200") && page.contains("Google Drive collegato"), "{page}");

    let authorized = waiter.await.unwrap().unwrap();
    assert_eq!(authorized.account_email.as_deref(), Some("mario@example.com"));
    let secret = GdriveSecret::parse(&authorized.secret).unwrap();
    assert_eq!(secret.refresh_token, "RT-new");
    assert_eq!(secret.client_secret, "csecret");
    assert_eq!(secret.access_token.as_deref(), Some("AT"));
    assert_eq!(flows.pending(), 0);

    // PKCE: the verifier sent to the token endpoint hashes to the challenge
    let requests = server.received_requests().await.unwrap();
    let token_req = requests.iter().find(|r| r.url.path() == "/token").unwrap();
    let form: std::collections::HashMap<String, String> =
        url::form_urlencoded::parse(&token_req.body).into_owned().collect();
    let challenge =
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(form["code_verifier"].as_bytes()));
    assert_eq!(challenge, params["code_challenge"]);
    assert_eq!(form["redirect_uri"], redirect);
    // a completed flow cannot be completed again
    assert_eq!(flows.complete(&start.flow_id).await.unwrap_err().code(), "not_found");
}

#[tokio::test]
async fn oauth_denied_cancelled_and_timeout() {
    let server = MockServer::start().await;
    let flows = OAuthFlows::with_endpoints(GdriveEndpoints::with_base(&server.uri()));

    // user denies consent
    let start = flows.start("cid", "csecret").await.unwrap();
    let params = auth_params(&start.auth_url);
    let waiter = {
        let (flows, id) = (flows.clone(), start.flow_id.clone());
        tokio::spawn(async move { flows.complete(&id).await })
    };
    let page = browser_get(&params["redirect_uri"], &format!("error=access_denied&state={}", params["state"])).await;
    assert!(page.contains("Autorizzazione non concessa"));
    assert_eq!(waiter.await.unwrap().unwrap_err().code(), "auth_failed");

    // cancelled while waiting
    let start = flows.start("cid", "csecret").await.unwrap();
    let waiter = {
        let (flows, id) = (flows.clone(), start.flow_id.clone());
        tokio::spawn(async move { flows.complete(&id).await })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;
    flows.cancel(&start.flow_id);
    assert!(waiter.await.unwrap().is_err());
    assert_eq!(flows.pending(), 0);

    // nobody answers
    let quick =
        OAuthFlows::with_endpoints_and_wait(GdriveEndpoints::with_base(&server.uri()), Duration::from_millis(100));
    let start = quick.start("cid", "csecret").await.unwrap();
    assert_eq!(quick.complete(&start.flow_id).await.unwrap_err().code(), "timeout");
    assert_eq!(quick.pending(), 0);

    assert_eq!(flows.start(" ", "x").await.unwrap_err().code(), "invalid_input");
    assert_eq!(flows.complete("unknown").await.unwrap_err().code(), "not_found");
}
