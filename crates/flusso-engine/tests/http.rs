//! End-to-end tests of the MCP Streamable HTTP server on a real socket (random port).

mod common;

use std::time::Duration;

use common::*;
use flusso_core::models::{
    ApiKeyScopes, GuidelineInput, GuidelineScope, Selector, ServerState, SettingsPatch, TAG_EMAIL_ID, TAG_FILE_ID,
};
use serde_json::{Value, json};

struct Server {
    h: Harness,
    base: String,
    client: reqwest::Client,
}

async fn server() -> Server {
    let h = harness();
    let status = h.engine.start_at("127.0.0.1:0".parse().unwrap()).await.unwrap();
    assert_eq!(status.state, ServerState::Running);
    assert_ne!(status.port, 0, "reports the actual port");
    let base = format!("http://127.0.0.1:{}", status.port);
    // reqwest is compiled without a bundled crypto provider (see flusso-files); without this
    // `cargo test -p flusso-engine` alone panics building the client.
    flusso_files::install_crypto_provider();
    Server { h, base, client: reqwest::Client::new() }
}

impl Server {
    async fn post(&self, key: Option<&str>, query: &str, body: Value) -> reqwest::Response {
        let mut req = self
            .client
            .post(format!("{}/mcp{query}", self.base))
            .header("Accept", "application/json, text/event-stream")
            .json(&body);
        if let Some(k) = key {
            req = req.bearer_auth(k);
        }
        req.send().await.unwrap()
    }

    async fn rpc(&self, key: &str, method: &str, params: Value) -> Value {
        self.rpc_q(key, "", method, params).await
    }

    async fn rpc_q(&self, key: &str, query: &str, method: &str, params: Value) -> Value {
        let r =
            self.post(Some(key), query, json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})).await;
        assert_eq!(r.status(), 200);
        r.json().await.unwrap()
    }

    async fn tool_names(&self, key: &str, query: &str) -> Vec<String> {
        let v = self.rpc_q(key, query, "tools/list", json!({})).await;
        v["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_owned()).collect()
    }
}

#[tokio::test]
async fn auth_origin_health_and_methods() {
    let s = server().await;
    let (_, key) = s.h.key("Claude", exec_scopes());
    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"});

    let r = s.post(None, "", init.clone()).await;
    assert_eq!(r.status(), 401);
    assert!(r.headers()["www-authenticate"].to_str().unwrap().starts_with("Bearer"));
    let r = s.post(Some("flusso_notarealkeynotarealkeynotarealkey1234"), "", init.clone()).await;
    assert_eq!(r.status(), 401);
    let (revoked, revoked_key) = s.h.key("Old", exec_scopes());
    s.h.store.revoke_api_key(&revoked.id).unwrap();
    assert_eq!(s.post(Some(&revoked_key), "", init.clone()).await.status(), 401);

    let bad_origin = s
        .client
        .post(format!("{}/mcp", s.base))
        .bearer_auth(&key)
        .header("Origin", "https://evil.example")
        .json(&init)
        .send()
        .await
        .unwrap();
    assert_eq!(bad_origin.status(), 403);
    let local_origin = s
        .client
        .post(format!("{}/mcp", s.base))
        .bearer_auth(&key)
        .header("Origin", "http://localhost:1420")
        .json(&init)
        .send()
        .await
        .unwrap();
    assert_eq!(local_origin.status(), 200);

    assert_eq!(s.client.get(format!("{}/mcp", s.base)).send().await.unwrap().status(), 405);
    let health: Value = s.client.get(format!("{}/health", s.base)).send().await.unwrap().json().await.unwrap();
    assert_eq!(health["status"], "ok");
    assert_eq!(health["paused"], false);

    let v = s.rpc(&key, "nope/nope", json!({})).await;
    assert_eq!(v["error"]["code"], -32601);
    let r = s
        .client
        .post(format!("{}/mcp", s.base))
        .bearer_auth(&key)
        .header("Content-Type", "application/json")
        .body("{not json")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["error"]["code"], -32700);
    let r = s
        .client
        .post(format!("{}/mcp", s.base))
        .bearer_auth(&key)
        .header("MCP-Protocol-Version", "1999-01-01")
        .json(&init)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);

    // notification only -> 202, no body
    let r = s.post(Some(&key), "", json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await;
    assert_eq!(r.status(), 202);
    s.h.engine.stop().await;
}

#[tokio::test]
async fn initialize_negotiates_and_carries_guidelines() {
    let s = server().await;
    s.h.store
        .create_guideline(&GuidelineInput {
            title: "Firma".into(),
            body: "Firma sempre come Mario.".into(),
            scope: GuidelineScope::Global,
            enabled: true,
            tag_ids: vec![],
        })
        .unwrap();
    s.h.store
        .create_guideline(&GuidelineInput {
            title: "Percorsi".into(),
            body: "Salva i report in report/.".into(),
            scope: GuidelineScope::Tags,
            enabled: true,
            tag_ids: vec![TAG_FILE_ID.into()],
        })
        .unwrap();
    let (_, key) = s.h.key("Claude", exec_scopes());

    let v = s
        .rpc(
            &key,
            "initialize",
            json!({"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}),
        )
        .await;
    let r = &v["result"];
    assert_eq!(r["protocolVersion"], "2025-03-26");
    assert_eq!(r["serverInfo"]["name"], "flusso-mcp");
    assert!(r["capabilities"]["tools"].is_object());
    let instructions = r["instructions"].as_str().unwrap();
    assert!(instructions.contains("Firma sempre come Mario.") && instructions.contains("Salva i report in report/."));

    let v = s.rpc(&key, "initialize", json!({"protocolVersion": "1999-01-01"})).await;
    assert_eq!(v["result"]["protocolVersion"], "2025-06-18", "falls back to the latest");

    // tool descriptions carry the tag guideline
    let v = s.rpc(&key, "tools/list", json!({})).await;
    let tools = v["result"]["tools"].as_array().unwrap();
    let write = tools.iter().find(|t| t["name"] == "files_write").unwrap();
    assert!(write["description"].as_str().unwrap().contains("Guidelines:\n- Percorsi: Salva i report"));
    assert_eq!(write["inputSchema"]["additionalProperties"], false);
    assert_eq!(write["annotations"]["readOnlyHint"], false);
    let send = tools.iter().find(|t| t["name"] == "mail_send").unwrap();
    assert!(!send["description"].as_str().unwrap().contains("Percorsi"));

    // prompts
    let v = s.rpc(&key, "prompts/list", json!({})).await;
    let prompts = v["result"]["prompts"].as_array().unwrap();
    assert_eq!(prompts.len(), 2);
    let name = prompts[0]["name"].as_str().unwrap().to_owned();
    let v = s.rpc(&key, "prompts/get", json!({"name": name})).await;
    assert!(v["result"]["messages"][0]["content"]["text"].as_str().unwrap().contains("Firma sempre"));
    let v = s.rpc(&key, "prompts/get", json!({"name": "missing"})).await;
    assert_eq!(v["error"]["code"], -32602);
    let v = s.rpc(&key, "resources/list", json!({})).await;
    assert_eq!(v["result"]["resources"], json!([]));

    // a mail-only key does not get the file guideline
    let (_, mail_key) =
        s.h.key("Mail", ApiKeyScopes { tools: Selector::Tags(vec![TAG_EMAIL_ID.into()]), ..exec_scopes() });
    let v = s.rpc(&mail_key, "initialize", json!({"protocolVersion": "2025-06-18"})).await;
    let instructions = v["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("Firma sempre") && !instructions.contains("Salva i report"));
    s.h.engine.stop().await;
}

#[tokio::test]
async fn tools_list_respects_scopes_and_tag_filter() {
    let s = server().await;
    let (_, all) = s.h.key("All", exec_scopes());
    let names = s.tool_names(&all, "").await;
    assert_eq!(names.len(), 22);

    let (_, reader) = s.h.key("Reader", ApiKeyScopes::default());
    let names = s.tool_names(&reader, "").await;
    assert!(names.contains(&"files_read".to_owned()) && !names.contains(&"files_write".to_owned()));

    let (_, mail) = s.h.key("Mail", ApiKeyScopes { tools: Selector::Tags(vec![TAG_EMAIL_ID.into()]), ..exec_scopes() });
    let names = s.tool_names(&mail, "").await;
    assert!(names.iter().all(|n| n.starts_with("mail_") || n.starts_with("flusso_")), "{names:?}");
    assert!(names.contains(&"mail_send".to_owned()));

    let (_, only) = s.h.key("Only", ApiKeyScopes { tools: Selector::Only(vec!["files_read".into()]), ..exec_scopes() });
    let names = s.tool_names(&only, "").await;
    assert_eq!(names.iter().filter(|n| !n.starts_with("flusso_")).collect::<Vec<_>>(), vec!["files_read"]);

    let names = s.tool_names(&all, "?tags=file").await;
    assert!(names.iter().all(|n| n.starts_with("files_") || n.starts_with("flusso_")), "{names:?}");
    assert!(names.contains(&"files_write".to_owned()));
    let names = s.tool_names(&all, "?tags=EMAIL,%20file").await;
    assert!(names.contains(&"mail_read".to_owned()) && names.contains(&"files_read".to_owned()));
    let names = s.tool_names(&all, "?tags=sconosciuto").await;
    assert!(names.iter().all(|n| n.starts_with("flusso_")), "unknown tags leave only system tools");

    // filtered-out tools cannot be called either
    let v = s.rpc_q(&all, "?tags=email", "tools/call", json!({"name": "files_list_roots", "arguments": {}})).await;
    assert_eq!(v["error"]["code"], -32602);
    s.h.engine.stop().await;
}

#[tokio::test]
async fn read_call_execute_call_approved_from_another_task_and_batch() {
    let s = server().await;
    s.h.set_wait(20);
    let (_, key) = s.h.key("Claude", exec_scopes());
    s.h.storage.put(&s.h.docs, "readme.txt", b"benvenuto");

    let v = s
        .rpc(&key, "tools/call", json!({"name": "files_read", "arguments": {"folder": "Docs", "path": "readme.txt"}}))
        .await;
    let r = &v["result"];
    assert_eq!(r["isError"], false);
    assert_eq!(r["structuredContent"]["content"], "benvenuto");
    let text: Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(text["content"], "benvenuto", "text content is the same JSON");

    // tool errors are results with isError, not protocol errors
    let v = s
        .rpc(&key, "tools/call", json!({"name": "files_read", "arguments": {"folder": "Docs", "path": "missing.txt"}}))
        .await;
    assert_eq!(v["result"]["isError"], true);
    let v = s.rpc(&key, "tools/call", json!({"name": "does_not_exist", "arguments": {}})).await;
    assert_eq!(v["error"]["code"], -32602);

    // execute: approved by "the user" from another task while the HTTP call waits
    let mut events = s.h.events.subscribe();
    let engine = s.h.engine.clone();
    let store = s.h.store.clone();
    let approver = tokio::spawn(async move {
        loop {
            let ev = events.recv().await.unwrap();
            if ev.name() == "queue-changed" && ev.payload()["pending"].as_u64() == Some(1) {
                let page = store
                    .list_actions(&flusso_core::models::ActionFilter {
                        statuses: vec![flusso_core::models::ActionStatus::Pending],
                        ..Default::default()
                    })
                    .unwrap();
                let id = page.items[0].id.clone();
                return engine.approve(&id, None).await.unwrap();
            }
        }
    });
    let v = tokio::time::timeout(
        Duration::from_secs(15),
        s.rpc(
            &key,
            "tools/call",
            json!({"name": "files_write", "arguments": {"folder": "Docs", "path": "out/report.txt", "content": "ok"}}),
        ),
    )
    .await
    .expect("answered after approval");
    let approved = approver.await.unwrap();
    let r = &v["result"];
    assert_eq!(r["isError"], false, "{r}");
    assert_eq!(r["structuredContent"]["status"], "done");
    assert_eq!(r["structuredContent"]["action_id"], approved.id.as_str());
    assert_eq!(s.h.storage.get(&s.h.docs, "out/report.txt").unwrap(), b"ok");

    // batch: requests answered in order, notifications skipped
    let r = s
        .post(
            Some(&key),
            "",
            json!([
                {"jsonrpc": "2.0", "id": "a", "method": "initialize", "params": {"protocolVersion": "2025-06-18"}},
                {"jsonrpc": "2.0", "method": "notifications/initialized"},
                {"jsonrpc": "2.0", "id": 2, "method": "ping"},
                {"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "files_list", "arguments": {"folder": "Docs"}}},
                {"jsonrpc": "1.0", "id": 4, "method": "ping"}
            ]),
        )
        .await;
    assert_eq!(r.status(), 200);
    let arr: Vec<Value> = r.json().await.unwrap();
    assert_eq!(arr.len(), 4);
    assert_eq!(arr[0]["id"], "a");
    assert!(arr[0]["result"]["instructions"].is_string());
    assert_eq!(arr[1]["id"], 2);
    assert_eq!(arr[2]["result"]["isError"], false);
    assert_eq!(arr[3]["error"]["code"], -32600);
    s.h.engine.stop().await;
}

#[tokio::test]
async fn paused_server_still_lists_but_refuses_calls() {
    let s = server().await;
    let (_, key) = s.h.key("Claude", exec_scopes());
    s.h.engine.set_paused(true).unwrap();
    let health: Value = s.client.get(format!("{}/health", s.base)).send().await.unwrap().json().await.unwrap();
    assert_eq!(health["paused"], true);
    let v = s.rpc(&key, "initialize", json!({"protocolVersion": "2025-06-18"})).await;
    assert!(v["result"].is_object());
    assert!(!s.tool_names(&key, "").await.is_empty());
    let v = s.rpc(&key, "tools/call", json!({"name": "files_list_roots", "arguments": {}})).await;
    assert_eq!(v["result"]["isError"], true);
    assert!(v["result"]["content"][0]["text"].as_str().unwrap().contains("paused"));
    s.h.engine.stop().await;
}

#[tokio::test]
async fn port_in_use_restart_and_stop() {
    let s = server().await;
    let port = s.h.engine.status().port;
    // a second engine on the same port fails with a clear error and an error status
    let other = harness();
    let err = other.engine.start_at(format!("127.0.0.1:{port}").parse().unwrap()).await.unwrap_err();
    assert!(err.to_string().contains("already in use"), "{err}");
    assert_eq!(other.engine.status().state, ServerState::Error);
    other.engine.stop().await;

    // restart() binds the configured port (pick a free one)
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    s.h.store.update_settings(&SettingsPatch { server_port: Some(free), ..Default::default() }).unwrap();
    let t = std::time::Instant::now();
    let st = s.h.engine.restart().await.unwrap();
    assert!(t.elapsed() < Duration::from_secs(2), "restart does not wait for idle keep-alive connections");
    assert_eq!(st.port, free);
    let health = s.client.get(format!("http://127.0.0.1:{free}/health")).send().await.unwrap();
    assert_eq!(health.status(), 200);
    assert!(s.client.get(format!("{}/health", s.base)).send().await.is_err(), "old port closed");
    let info = s.h.engine.server_info();
    assert_eq!(info.mcp_url, format!("http://127.0.0.1:{free}/mcp"));

    let t = std::time::Instant::now();
    s.h.engine.stop().await;
    assert!(t.elapsed() < Duration::from_secs(2), "stop is quick");
    assert_eq!(s.h.engine.status().state, ServerState::Stopped);
    assert!(s.client.get(format!("http://127.0.0.1:{free}/health")).send().await.is_err());
}

#[tokio::test]
async fn client_disconnect_does_not_lose_the_action() {
    let s = server().await;
    s.h.set_wait(30);
    let (_, key) = s.h.key("Claude", exec_scopes());
    let body = json!({"jsonrpc": "2.0", "id": 9, "method": "tools/call",
                      "params": {"name": "files_mkdir", "arguments": {"folder": "Docs", "path": "keep"}}});
    let r = s
        .client
        .post(format!("{}/mcp", s.base))
        .bearer_auth(&key)
        .timeout(Duration::from_millis(500))
        .json(&body)
        .send()
        .await;
    assert!(r.is_err(), "the client gave up while the call was waiting");
    let id = s.h.wait_pending().await;
    let done = s.h.engine.approve(&id, None).await.unwrap();
    assert_eq!(done.status, flusso_core::models::ActionStatus::Done);
    s.h.engine.stop().await;
}
