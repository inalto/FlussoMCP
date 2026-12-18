//! End-to-end run of the real stack without the GUI: SQLite store on a temporary data dir, the
//! file-only vault, the real `flusso-files` backend on a temporary local folder, the real
//! `flusso-mail` backend (never contacted here) and the MCP server on a random port, driven with
//! real HTTP requests (DESIGN section 10).
//!
//! When the env var `FLUSSO_CONTRACT_DUMP` names a file (relative to the workspace root), the JSON of the main entities as the
//! backend serializes them is written there; `scripts/check-contract.mjs` type-checks it against
//! `src/lib/api/types.ts`.

use std::sync::Arc;

use flusso_core::models::{
    ActionFilter, ActivityFilter, ApiKeyInput, ApiKeyScopes, AutoRuleInput, CATEGORY_DOCUMENTS_ID,
    CATEGORY_PROJECTS_ID, FolderAccess, FolderConfig, FolderInput, GdriveConfig, GuidelineInput, GuidelineScope,
    LocalConfig, MailAccountInput, MailSecurity, ResourceKind, RuleFromAction, SettingsPatch, TAG_FILE_ID, TagInput,
    WebdavConfig,
};
use flusso_core::{DataPaths, EventBus, SecretVault, Store, config};
use flusso_engine::Engine;
use serde_json::{Value, json};

struct Client {
    http: reqwest::Client,
    url: String,
    key: String,
}

impl Client {
    async fn rpc(&self, method: &str, params: Value) -> Value {
        let r = self
            .http
            .post(&self.url)
            .bearer_auth(&self.key)
            .header("Accept", "application/json, text/event-stream")
            .json(&json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": params}))
            .send()
            .await
            .expect("request");
        assert_eq!(r.status(), 200, "{method}");
        let v: Value = r.json().await.expect("json body");
        assert!(v.get("error").is_none(), "{method} returned a JSON-RPC error: {v}");
        v["result"].clone()
    }

    async fn call(&self, tool: &str, args: Value) -> Value {
        self.rpc("tools/call", json!({"name": tool, "arguments": args})).await
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_stack_over_http() {
    // reqwest is compiled without a bundled crypto provider (see flusso-files).
    flusso_files::install_crypto_provider();
    let data = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("hello.txt"), "Ciao mondo\n").unwrap();
    std::fs::create_dir(root.path().join("sub")).unwrap();
    std::fs::write(root.path().join("sub").join("note.md"), "# Nota\n").unwrap();

    let paths = DataPaths::at(data.path());
    paths.ensure().unwrap();
    let store = Store::open(paths.db_path()).unwrap();
    let vault = SecretVault::open_file_only(store.clone(), &paths).unwrap();
    store.update_settings(&SettingsPatch { approval_wait_seconds: Some(0), ..Default::default() }).unwrap();

    let folder = store
        .create_folder(&FolderInput {
            category_id: CATEGORY_DOCUMENTS_ID.into(),
            name: "Lavoro".into(),
            config: FolderConfig::Local(LocalConfig { path: root.path().to_string_lossy().into_owned() }),
            access: FolderAccess::ReadWrite,
            enabled: true,
            tag_ids: None,
        })
        .unwrap();
    let created = store
        .create_api_key(&ApiKeyInput {
            name: "Smoke".into(),
            scopes: ApiKeyScopes { allow_execute: true, ..ApiKeyScopes::default() },
            note: None,
            expires_at: None,
        })
        .unwrap();

    let events = EventBus::default();
    let engine = Engine::new(
        store.clone(),
        vault.clone(),
        Arc::new(flusso_mail::ImapSmtpBackend::new()),
        Arc::new(flusso_files::FilesBackend::new()),
        events,
    );
    let status = engine.start_at("127.0.0.1:0".parse().unwrap()).await.unwrap();
    let base = format!("http://127.0.0.1:{}", status.port);
    let c = Client { http: reqwest::Client::new(), url: format!("{base}/mcp"), key: created.plaintext.clone() };

    // health
    let health: Value = c.http.get(format!("{base}/health")).send().await.unwrap().json().await.unwrap();
    assert_eq!(health["status"], "ok");

    // initialize + initialized notification
    let init = c
        .rpc(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "smoke", "version": "1"}}),
        )
        .await;
    assert_eq!(init["protocolVersion"], "2025-06-18");
    assert!(init["instructions"].as_str().is_some_and(|s| !s.is_empty()));
    let r = c
        .http
        .post(&c.url)
        .bearer_auth(&c.key)
        .json(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 202);

    // tools/list
    let tools = c.rpc("tools/list", json!({})).await;
    let names: Vec<&str> = tools["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    for n in ["files_list_roots", "files_list", "files_read", "files_write", "mail_send", "flusso_action_status"] {
        assert!(names.contains(&n), "{n} missing from tools/list: {names:?}");
    }

    // reads
    let roots = c.call("files_list_roots", json!({})).await;
    assert_eq!(roots["isError"], false, "{roots}");
    assert!(roots.to_string().contains("Lavoro"));
    let list = c.call("files_list", json!({"folder": "Lavoro", "path": ""})).await;
    assert_eq!(list["isError"], false, "{list}");
    let listed = list["structuredContent"].to_string();
    assert!(listed.contains("hello.txt") && listed.contains("sub"), "{listed}");
    let read = c.call("files_read", json!({"folder": "Lavoro", "path": "hello.txt"})).await;
    assert_eq!(read["isError"], false, "{read}");
    assert!(read["structuredContent"].to_string().contains("Ciao mondo"), "{read}");
    let escape = c.call("files_read", json!({"folder": "Lavoro", "path": "../secret.txt"})).await;
    assert_eq!(escape["isError"], true, "path traversal must fail: {escape}");

    // files_write: stays pending, file untouched
    let w = c
        .call(
            "files_write",
            json!({"folder": "Lavoro", "path": "hello.txt", "content": "Ciao FlussoMCP\n", "overwrite": true}),
        )
        .await;
    assert_eq!(w["structuredContent"]["status"], "pending", "{w}");
    let write_id = w["structuredContent"]["action_id"].as_str().unwrap().to_owned();
    assert_eq!(std::fs::read_to_string(root.path().join("hello.txt")).unwrap(), "Ciao mondo\n");
    let pending_action = store.get_action(&write_id).unwrap();
    assert!(pending_action.preview.is_some(), "file writes carry a diff preview");
    assert_eq!(pending_action.resource_id.as_deref(), Some(folder.id.as_str()));

    // approve through the Engine API
    let done = engine.approve(&write_id, Some("ok".into())).await.unwrap();
    assert_eq!(done.status, flusso_core::models::ActionStatus::Done, "{:?}", done.error);
    assert_eq!(std::fs::read_to_string(root.path().join("hello.txt")).unwrap(), "Ciao FlussoMCP\n");
    let st = c.call("flusso_action_status", json!({"action_id": write_id})).await;
    assert_eq!(st["structuredContent"]["status"], "done", "{st}");
    assert_eq!(st["isError"], false);

    // a rejected call
    let d = c.call("files_delete", json!({"folder": "Lavoro", "path": "sub/note.md"})).await;
    assert_eq!(d["structuredContent"]["status"], "pending", "{d}");
    let del_id = d["structuredContent"]["action_id"].as_str().unwrap().to_owned();
    let rejected = engine.reject(&del_id, Some("Non cancellare le note".into())).await.unwrap();
    assert_eq!(rejected.status, flusso_core::models::ActionStatus::Rejected);
    let st = c.call("flusso_action_status", json!({"action_id": del_id})).await;
    assert_eq!(st["structuredContent"]["status"], "rejected", "{st}");
    // The status query itself succeeded: only the executive call reports isError.
    assert_eq!(st["isError"], false);
    assert!(st.to_string().contains("Non cancellare le note"));
    assert!(root.path().join("sub").join("note.md").exists());

    // an operation preview (left pending)
    let mk = c.call("files_mkdir", json!({"folder": "Lavoro", "path": "nuova"})).await;
    assert_eq!(mk["structuredContent"]["status"], "pending", "{mk}");
    let mk_id = mk["structuredContent"]["action_id"].as_str().unwrap().to_owned();

    let account = store
        .create_mail_account(&MailAccountInput {
            name: "Lavoro".into(),
            email: "mario@example.com".into(),
            display_name: Some("Mario Rossi".into()),
            username: "mario@example.com".into(),
            imap_host: "imap.example.com".into(),
            imap_port: 993,
            imap_security: MailSecurity::Tls,
            smtp_host: "smtp.example.com".into(),
            smtp_port: 587,
            smtp_security: MailSecurity::Starttls,
            signature: None,
            can_send: true,
            enabled: true,
            tag_ids: None,
        })
        .unwrap();
    vault.put(&flusso_core::models::mail_secret_ref(&account.id), "not-a-real-password").unwrap();
    store.set_mail_account_secret_ref(&account.id, Some(&flusso_core::models::mail_secret_ref(&account.id))).unwrap();
    // mail_send is queued with a rendered preview; nothing is sent while it is pending.
    let m = c
        .call(
            "mail_send",
            json!({"account": "Lavoro", "to": ["Anna <anna@example.com>"], "subject": "Preventivo", "body": "Ciao Anna,\nin allegato."}),
        )
        .await;
    assert_eq!(m["structuredContent"]["status"], "pending", "{m}");
    let mail_id = m["structuredContent"]["action_id"].as_str().unwrap().to_owned();
    let folder_test = engine.test_folder(&folder, None).await;
    assert!(folder_test.ok, "{folder_test:?}");

    // "approve and always allow": the rule plus the action as it ended up
    let mk2 = c.call("files_mkdir", json!({"folder": "Lavoro", "path": "da-regola"})).await;
    assert_eq!(mk2["structuredContent"]["status"], "pending", "{mk2}");
    let mk2_id = mk2["structuredContent"]["action_id"].as_str().unwrap().to_owned();
    let ruled = engine
        .create_rule_from_action(&mk2_id, &RuleFromAction { same_key: true, same_resource: true, note: None })
        .await
        .unwrap();
    assert_eq!(ruled.action.status, flusso_core::models::ActionStatus::Done, "{:?}", ruled.action.error);
    assert!(root.path().join("da-regola").is_dir());

    if let Ok(dump) = std::env::var("FLUSSO_CONTRACT_DUMP") {
        // A relative path is taken from the workspace root (cargo runs tests in the crate dir).
        let dump = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(dump);
        let account = store.get_mail_account(&account.id).unwrap();
        // Before the general samples: keys, actions, activity and settings then carry Telegram data.
        let telegram = telegram_samples(&engine, &store).await;
        let samples = contract_samples(&engine, &store, &paths, &created, [&write_id, &del_id, &mk_id, &mail_id]);
        let mut samples = samples;
        for (name, value) in telegram.as_object().unwrap() {
            samples[name.as_str()] = value.clone();
        }
        samples["MailAccount"] = serde_json::to_value(account).unwrap();
        samples["ConnectionTestResult"] = serde_json::to_value(folder_test).unwrap();
        samples["RuleFromActionResult"] = serde_json::to_value(&ruled).unwrap();
        std::fs::write(&dump, serde_json::to_string_pretty(&samples).unwrap()).unwrap();
    }

    engine.stop().await;
}

/// Telegram entities as the backend serializes them (DESIGN section 11.12). No bot is contacted:
/// approver, chat and messages are written to the store, and the `telegram_send_message` action
/// is rejected by a Telegram approver through the same engine call the bot service uses.
async fn telegram_samples(engine: &Engine, store: &Store) -> Value {
    use flusso_core::models::{
        Decider, Selector, TAG_TELEGRAM_ID, TagTargetKind, TelegramBot, TelegramChatAccess, TelegramChatKind,
        TelegramConflictReason, TelegramConnection, TelegramDirection, TelegramLink, TelegramLinkFailure,
        TelegramMessageKind, TelegramScope, TelegramStatus,
    };
    use flusso_core::store::NewTelegramMessage;

    let at = chrono::DateTime::parse_from_rfc3339("2026-12-01T10:00:00.000Z").unwrap().to_utc();
    let bot = TelegramBot {
        id: 123_456_789,
        username: "flusso_test_bot".into(),
        name: "Flusso".into(),
        can_read_group_messages: Some(false),
    };
    store.set_telegram_bot(&bot).unwrap();
    let (approver, _) = store.link_telegram_approver(555, 555, "Mario", Some("mario")).unwrap();
    store.touch_telegram_approver(&approver.id).unwrap();
    let approver = store.get_telegram_approver(&approver.id).unwrap();
    store.link_telegram_approver(556, 556, "Anna", None).unwrap();
    let chat = store
        .observe_telegram_chat(-1_001_234_567_890, TelegramChatKind::Supergroup, "Famiglia", Some("famiglia"))
        .unwrap();
    let chat = store.set_telegram_chat_access(&chat.id, TelegramChatAccess::Allowed).unwrap();
    store.set_tags_for_target(TagTargetKind::TelegramChat, &chat.id, &[TAG_TELEGRAM_ID.into()]).unwrap();
    store.observe_telegram_chat(555, TelegramChatKind::Private, "Mario", None).unwrap();
    let blocked = store.observe_telegram_chat(-7, TelegramChatKind::Channel, "Spam", None).unwrap();
    store.set_telegram_chat_access(&blocked.id, TelegramChatAccess::Blocked).unwrap();
    let incoming = NewTelegramMessage {
        chat_id: chat.id.clone(),
        tg_message_id: 1,
        direction: TelegramDirection::In,
        sender_tg_id: Some(77),
        sender_name: Some("Anna".into()),
        sender_username: Some("anna".into()),
        sender_is_bot: false,
        kind: TelegramMessageKind::Text,
        text: "A che ora?".into(),
        date: at,
        reply_to_tg_message_id: None,
        action_id: None,
    };
    let first = store.insert_telegram_message(&incoming).unwrap().unwrap();
    store
        .insert_telegram_message(&NewTelegramMessage {
            tg_message_id: 2,
            kind: TelegramMessageKind::Media,
            text: String::new(),
            sender_name: None,
            sender_username: None,
            reply_to_tg_message_id: Some(1),
            ..incoming.clone()
        })
        .unwrap();

    // A key with Telegram permissions proposes a message; an approver rejects it from Telegram.
    let key = store
        .create_api_key(&ApiKeyInput {
            name: "Con Telegram".into(),
            scopes: ApiKeyScopes {
                allow_execute: true,
                telegram: TelegramScope { chats: Selector::Only(vec![chat.id.clone()]), read: true, send: true },
                ..ApiKeyScopes::default()
            },
            note: None,
            expires_at: None,
        })
        .unwrap()
        .key;
    let ctx = flusso_engine::CallContext::new(key);
    let queued = engine
        .call_tool(&ctx, "telegram_send_message", json!({"chat": "Famiglia", "text": "Alle 20", "reply_to": first.id}))
        .await
        .unwrap();
    assert_eq!(queued.structured["status"], "pending", "{}", queued.text);
    let pending = store.get_action(queued.structured["action_id"].as_str().unwrap()).unwrap();
    let rejected = engine.reject_as(&pending.id, &Decider::telegram(&approver), None).await.unwrap();
    assert_eq!(rejected.decided_by_name.as_deref(), Some("Mario"));
    let read = engine.call_tool(&ctx, "telegram_read_messages", json!({"chat": chat.id})).await.unwrap();
    assert_eq!(read.structured["untrusted_content"], true, "{}", read.text);
    assert_eq!(read.structured["count"], 2);

    let link = TelegramLink {
        code: "ABCD2345".into(),
        url: "https://t.me/flusso_test_bot?start=ABCD2345".into(),
        expires_at: at,
        wrong_attempts: 1,
    };
    let (approvers, chats_allowed, chats_pending) = store.telegram_counts().unwrap();
    let status = |connection: TelegramConnection| TelegramStatus {
        connection,
        bot: Some(bot.clone()),
        approvers,
        chats_allowed,
        chats_pending,
        link: None,
        link_failure: None,
        needs_review: false,
    };
    let statuses = vec![
        TelegramStatus { bot: None, ..status(TelegramConnection::NotConfigured) },
        status(TelegramConnection::Disabled),
        status(TelegramConnection::Connecting),
        TelegramStatus { link: Some(link.clone()), ..status(TelegramConnection::Online { since: at }) },
        status(TelegramConnection::Offline {
            error: "cannot reach Telegram: connection failed".into(),
            retry_at: Some(at),
        }),
        status(TelegramConnection::Offline { error: "Telegram did not answer in time".into(), retry_at: None }),
        status(TelegramConnection::Unauthorized),
        status(TelegramConnection::Conflict { reason: TelegramConflictReason::OtherConsumer }),
        status(TelegramConnection::Conflict { reason: TelegramConflictReason::Webhook }),
        TelegramStatus {
            link_failure: Some(TelegramLinkFailure::Expired),
            needs_review: true,
            ..status(TelegramConnection::Stopped)
        },
        TelegramStatus {
            link_failure: Some(TelegramLinkFailure::TooManyAttempts),
            ..status(TelegramConnection::Online { since: at })
        },
    ];
    json!({
        "TelegramStatus[]": statuses,
        "TelegramBot": bot,
        "TelegramLink": link,
        "TelegramApprover[]": store.list_telegram_approvers().unwrap(),
        "TelegramChat[]": store.list_telegram_chats().unwrap(),
        "Page<TelegramMessage>": store.list_telegram_messages(&chat.id, None, None, None).unwrap(),
        "TelegramPreview": pending.preview,
        // decided_by `telegram:<id>` with the approver's name
        "Action": rejected,
    })
}

/// JSON of the main entities, keyed by the TypeScript type they must satisfy.
fn contract_samples(
    engine: &Engine,
    store: &Store,
    paths: &DataPaths,
    created: &flusso_core::models::CreatedApiKey,
    action_ids: [&str; 4],
) -> Value {
    let webdav = store
        .create_folder(&FolderInput {
            category_id: CATEGORY_PROJECTS_ID.into(),
            name: "Nextcloud".into(),
            config: FolderConfig::Webdav(WebdavConfig {
                base_url: "https://cloud.example.com/remote.php/dav/files/mario".into(),
                username: "mario".into(),
                root_path: "/".into(),
            }),
            access: FolderAccess::Read,
            enabled: true,
            tag_ids: Some(vec![TAG_FILE_ID.into()]),
        })
        .unwrap();
    let gdrive = store
        .create_folder(&FolderInput {
            category_id: CATEGORY_PROJECTS_ID.into(),
            name: "Drive".into(),
            config: FolderConfig::Gdrive(GdriveConfig {
                client_id: "id.apps.googleusercontent.com".into(),
                root_folder_id: "root".into(),
                account_email: None,
            }),
            access: FolderAccess::ReadWrite,
            enabled: true,
            tag_ids: None,
        })
        .unwrap();
    let tag = store
        .create_tag(&TagInput { name: "lavoro".into(), color: "#0B6E79".into(), description: Some("Lavoro".into()) })
        .unwrap();
    let guideline = store
        .create_guideline(&GuidelineInput {
            title: "Tono".into(),
            body: "Scrivi in modo cordiale.".into(),
            scope: GuidelineScope::Tags,
            enabled: true,
            tag_ids: vec![tag.id.clone()],
        })
        .unwrap();
    let rule = store
        .create_auto_rule(&AutoRuleInput {
            tool: "files_mkdir".into(),
            api_key_id: Some(created.key.id.clone()),
            resource_kind: Some(ResourceKind::Folder),
            resource_id: Some(webdav.id.clone()),
            note: Some("cartelle".into()),
            enabled: true,
        })
        .unwrap();
    let backup = config::backup_now(store, &paths.backups_dir(), 3).unwrap();
    let bundle = config::export_config(store, None, None).unwrap();
    let import_preview = config::preview_import(store, &bundle).unwrap();
    let actions: Vec<Value> =
        action_ids.iter().map(|id| serde_json::to_value(store.get_action(id).unwrap()).unwrap()).collect();
    json!({
        "Action[]": actions,
        "Page<Action>": store.list_actions(&ActionFilter::default()).unwrap(),
        "ActionCounts": store.action_counts().unwrap(),
        "CreatedApiKey": created,
        "ApiKey[]": store.list_api_keys().unwrap(),
        "Folder[]": store.list_folders().unwrap(),
        "Folder": gdrive,
        "Category[]": store.list_categories().unwrap(),
        "TagWithUsage[]": store.list_tags_with_usage().unwrap(),
        "Guideline": guideline,
        "AutoRule": rule,
        "ToolInfo[]": engine.tools().unwrap(),
        "GuidelinesPreview": engine.guidelines_preview(None, None).unwrap(),
        "Settings": store.get_settings().unwrap(),
        "ServerStatus": engine.status(),
        "ServerInfo": engine.server_info(),
        "Page<ActivityEntry>": store.list_activity(&ActivityFilter::default()).unwrap(),
        "BackupInfo": backup,
        "ImportPreview": import_preview,
    })
}
