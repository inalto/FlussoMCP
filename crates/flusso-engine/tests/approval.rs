//! Approval engine rules (DESIGN section 5) exercised through the public `Engine` API with
//! in-memory backends.

mod common;

use std::time::Duration;

use common::*;
use flusso_core::models::{
    ActionFilter, ActionPreview, ActionStatus, ActivityFilter, ActivityKind, ApiKeyScopes, AutoApproveDuration,
    AutoRuleInput, DecidedBy, EmailPreviewMode, FilePreviewOp, GuidelineInput, GuidelineScope, KeyApproval, NewAction,
    ResourceKind, RuleFromAction, Selector, TAG_EMAIL_ID, TAG_FILE_ID, ToolApproval, ToolSettingsPatch,
};
use flusso_core::now;
use flusso_engine::{CallContext, CallError, ToolResult};
use serde_json::{Value, json};

fn write_args(h: &Harness, path: &str, content: &str) -> Value {
    json!({"folder": h.docs.name, "path": path, "content": content})
}

async fn call(h: &Harness, key: &flusso_core::models::ApiKey, tool: &str, args: Value) -> ToolResult {
    h.engine.call_tool(&CallContext::new(key.clone()), tool, args).await.expect("protocol-level success")
}

fn status(r: &ToolResult) -> &str {
    r.structured["status"].as_str().unwrap_or_default()
}

fn action_count(h: &Harness) -> u64 {
    h.store.list_actions(&ActionFilter::default()).unwrap().total
}

#[tokio::test]
async fn read_tool_runs_immediately_and_is_logged() {
    let h = harness();
    let (key, _) = h.key("Claude", exec_scopes());
    let r = call(&h, &key, "files_list_roots", json!({})).await;
    assert!(!r.is_error, "{}", r.text);
    let names: Vec<&str> =
        r.structured["folders"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert_eq!(names.len(), 2);
    assert!(names.contains(&"Docs") && names.contains(&"Archivio"));

    h.storage.put(&h.docs, "note.txt", b"ciao");
    let r = call(&h, &key, "files_read", json!({"folder": "docs", "path": "note.txt"})).await;
    assert_eq!(r.structured["content"], "ciao", "folder names are case-insensitive");

    let log = h.store.list_activity(&ActivityFilter { kinds: vec![ActivityKind::Read], ..Default::default() }).unwrap();
    assert_eq!(log.total, 2);
    assert!(log.items.iter().all(|e| e.ok && e.duration_ms.is_some() && e.api_key_id.as_deref() == Some(&key.id)));
    assert_eq!(action_count(&h), 0, "reads never enter the queue");
}

#[tokio::test]
async fn pending_then_approve_executes_once() {
    let h = harness();
    h.set_wait(0);
    let (key, _) = h.key("Claude", exec_scopes());
    let r = call(&h, &key, "files_write", write_args(&h, "a/b.txt", "riga 1\n")).await;
    assert!(!r.is_error);
    assert_eq!(status(&r), "pending");
    assert!(r.text.contains("flusso_action_status"), "tells the model how to follow up");
    let id = r.structured["action_id"].as_str().unwrap().to_owned();
    assert!(h.storage.get(&h.docs, "a/b.txt").is_none(), "nothing runs before approval");

    let a = h.store.get_action(&id).unwrap();
    assert_eq!(a.status, ActionStatus::Pending);
    assert!(a.expires_at.is_some());
    assert_eq!(a.resource_kind, Some(ResourceKind::Folder));
    match a.preview.unwrap() {
        ActionPreview::File(p) => {
            assert_eq!(p.operation, FilePreviewOp::Create);
            assert!(p.diff.unwrap().contains("+riga 1"));
        }
        other => panic!("unexpected preview {other:?}"),
    }

    let done = h.engine.approve(&id, Some("ok".into())).await.unwrap();
    assert_eq!(done.status, ActionStatus::Done);
    assert_eq!(done.decided_by, Some(DecidedBy::User));
    assert_eq!(h.storage.get(&h.docs, "a/b.txt").unwrap(), b"riga 1\n");
    assert!(h.engine.approve(&id, None).await.is_err(), "already decided");
    assert_eq!(h.storage.writes(), 1);

    let st = call(&h, &key, "flusso_action_status", json!({"action_id": id})).await;
    assert_eq!(status(&st), "done");
    assert_eq!(st.structured["result"]["path"], "a/b.txt");
}

#[tokio::test]
async fn waiting_call_returns_the_outcome_when_approved_in_time() {
    let h = harness();
    h.set_wait(20);
    let (key, _) = h.key("Claude", exec_scopes());
    let engine = h.engine.clone();
    let args = write_args(&h, "x.txt", "x");
    let k = key.clone();
    let call_task =
        tokio::spawn(async move { engine.call_tool(&CallContext::new(k), "files_write", args).await.unwrap() });
    let id = h.wait_pending().await;
    let started = std::time::Instant::now();
    h.engine.approve(&id, None).await.unwrap();
    let r = call_task.await.unwrap();
    assert!(started.elapsed() < Duration::from_secs(5), "woken by the decision, not by the timeout");
    assert!(!r.is_error, "{}", r.text);
    assert_eq!(status(&r), "done");
    assert_eq!(r.structured["action_id"], id.as_str());
}

#[tokio::test]
async fn timeout_returns_pending_and_keeps_the_action() {
    let h = harness();
    h.set_wait(1);
    let (key, _) = h.key("Claude", exec_scopes());
    let started = std::time::Instant::now();
    let r = call(&h, &key, "files_mkdir", json!({"folder": h.docs.id, "path": "nuova"})).await;
    assert!(started.elapsed() >= Duration::from_millis(900));
    assert_eq!(status(&r), "pending");
    assert!(!r.is_error);
    assert!(r.structured["message"].as_str().unwrap().contains("Do NOT call the tool again"));
    let id = r.structured["action_id"].as_str().unwrap();
    assert_eq!(h.store.get_action(id).unwrap().status, ActionStatus::Pending);
    // a later approval still runs it
    assert_eq!(h.engine.approve(id, None).await.unwrap().status, ActionStatus::Done);
}

#[tokio::test]
async fn rejection_returns_the_note_to_the_model() {
    let h = harness();
    h.set_wait(20);
    let (key, _) = h.key("Claude", exec_scopes());
    let engine = h.engine.clone();
    let args = write_args(&h, "x.txt", "x");
    let call_task =
        tokio::spawn(async move { engine.call_tool(&CallContext::new(key), "files_write", args).await.unwrap() });
    let id = h.wait_pending().await;
    let a = h.engine.reject(&id, Some("usa la cartella Progetti".into())).await.unwrap();
    assert_eq!(a.status, ActionStatus::Rejected);
    let r = call_task.await.unwrap();
    assert!(r.is_error);
    assert_eq!(status(&r), "rejected");
    assert!(r.text.contains("usa la cartella Progetti"));
    assert_eq!(h.storage.writes(), 0);
    assert!(h.engine.reject(&id, None).await.is_err());
}

#[tokio::test]
async fn edit_then_approve_revalidates_and_reports_the_change() {
    let h = harness();
    h.set_wait(0);
    let (key, _) = h.key("Claude", exec_scopes());
    let r = call(&h, &key, "files_write", write_args(&h, "draft.txt", "prima")).await;
    let id = r.structured["action_id"].as_str().unwrap().to_owned();

    // invalid edit: path escaping the root
    let bad = json!({"folder": h.docs.name, "path": "../evil.txt", "content": "x"});
    assert!(h.engine.preview_args(&id, bad.clone()).await.is_err());
    assert!(h.engine.edit_and_approve(&id, bad, None).await.is_err());
    // edit towards a read-only folder is refused
    let ro = json!({"folder": h.archive.name, "path": "x.txt", "content": "x"});
    assert!(h.engine.edit_and_approve(&id, ro, None).await.is_err());

    let edited = json!({"folder": h.docs.name, "path": "final.txt", "content": "dopo"});
    let draft = h.engine.preview_args(&id, edited.clone()).await.unwrap();
    assert!(draft.summary.contains("final.txt"));
    let done = h.engine.edit_and_approve(&id, edited, Some("corretto".into())).await.unwrap();
    assert_eq!(done.status, ActionStatus::Done);
    assert_eq!(done.original_args.as_ref().unwrap()["path"], "draft.txt");
    assert_eq!(h.storage.get(&h.docs, "final.txt").unwrap(), b"dopo");
    assert!(h.storage.get(&h.docs, "draft.txt").is_none());

    let st = call(&h, &key, "flusso_action_status", json!({"action_id": id})).await;
    assert_eq!(st.structured["arguments_modified_by_user"], true);
    assert_eq!(st.structured["final_arguments"]["path"], "final.txt");
    assert!(st.structured["message"].as_str().unwrap().contains("modified the arguments"));
}

#[tokio::test]
async fn key_auto_approve_runs_immediately() {
    let h = harness();
    let (key, _) = h.key("Bot", ApiKeyScopes { approval: KeyApproval::AutoApprove, ..exec_scopes() });
    let r = call(&h, &key, "files_write", write_args(&h, "auto.txt", "x")).await;
    assert_eq!(status(&r), "done", "{}", r.text);
    let a = h.store.get_action(r.structured["action_id"].as_str().unwrap()).unwrap();
    assert_eq!(a.decided_by, Some(DecidedBy::Key), "the action is still recorded with who decided");
    assert!(a.expires_at.is_none());
}

/// While an update installs, nothing may start executing: the user's approvals are refused
/// and automatic approvals wait in the queue (they survive the restart).
#[tokio::test]
async fn approval_hold_refuses_approvals_and_queues_automatic_ones() {
    let h = harness();
    h.set_wait(0);
    let (key, _) = h.key("Claude", exec_scopes());
    let (bot, _) = h.key("Bot", ApiKeyScopes { approval: KeyApproval::AutoApprove, ..exec_scopes() });
    let r = call(&h, &key, "files_write", write_args(&h, "manual.txt", "x")).await;
    let pending_id = r.structured["action_id"].as_str().unwrap().to_owned();

    h.engine.hold_approvals(true);
    assert!(h.engine.approvals_held());
    let err = h.engine.approve(&pending_id, None).await.unwrap_err();
    assert!(err.to_string().contains(flusso_engine::APPROVALS_HELD), "{err}");
    assert_eq!(h.store.get_action(&pending_id).unwrap().status, ActionStatus::Pending, "still waiting");

    let r = call(&h, &bot, "files_write", write_args(&h, "auto.txt", "x")).await;
    assert_eq!(status(&r), "pending", "an auto-approve key waits while the hold is on");
    let auto_id = r.structured["action_id"].as_str().unwrap().to_owned();
    let a = h.store.get_action(&auto_id).unwrap();
    assert_eq!(a.decided_by, None);
    assert!(a.expires_at.is_some());
    assert!(h.storage.get(&h.docs, "auto.txt").is_none(), "nothing ran");

    h.engine.hold_approvals(false);
    assert_eq!(h.engine.approve(&pending_id, None).await.unwrap().status, ActionStatus::Done);
    let r = call(&h, &bot, "files_write", write_args(&h, "auto2.txt", "x")).await;
    assert_eq!(status(&r), "done", "{}", r.text);
}

#[tokio::test]
async fn always_ask_beats_global_auto_tool_auto_and_rules() {
    let h = harness();
    h.set_wait(0);
    let (key, _) = h.key("Careful", ApiKeyScopes { approval: KeyApproval::AlwaysAsk, ..exec_scopes() });
    h.engine.set_auto_approve(AutoApproveDuration::Forever).unwrap();
    h.engine
        .update_tool("files_write", &ToolSettingsPatch { approval: Some(ToolApproval::Auto), ..Default::default() })
        .unwrap();
    h.store
        .create_auto_rule(&AutoRuleInput {
            tool: "files_write".into(),
            api_key_id: None,
            resource_kind: None,
            resource_id: None,
            note: None,
            enabled: true,
        })
        .unwrap();
    let r = call(&h, &key, "files_write", write_args(&h, "x.txt", "x")).await;
    assert_eq!(status(&r), "pending");
}

#[tokio::test]
async fn global_auto_approve_window() {
    let h = harness();
    h.set_wait(0);
    let (key, _) = h.key("Claude", exec_scopes());
    let s = h.engine.set_auto_approve(AutoApproveDuration::Minutes15).unwrap();
    assert!(s.approval.auto_all_until.is_active(now()));
    let r = call(&h, &key, "files_mkdir", json!({"folder": "Docs", "path": "d1"})).await;
    assert_eq!(status(&r), "done");
    assert_eq!(r.structured["decided_by"], "auto");
    h.engine.set_auto_approve(AutoApproveDuration::Off).unwrap();
    let r = call(&h, &key, "files_mkdir", json!({"folder": "Docs", "path": "d2"})).await;
    assert_eq!(status(&r), "pending");
}

#[tokio::test]
async fn tool_policies_auto_block_and_disabled() {
    let h = harness();
    h.set_wait(0);
    let (key, _) = h.key("Claude", exec_scopes());
    h.engine
        .update_tool("files_mkdir", &ToolSettingsPatch { approval: Some(ToolApproval::Auto), ..Default::default() })
        .unwrap();
    assert_eq!(status(&call(&h, &key, "files_mkdir", json!({"folder": "Docs", "path": "d"})).await), "done");

    h.engine
        .update_tool("files_delete", &ToolSettingsPatch { approval: Some(ToolApproval::Block), ..Default::default() })
        .unwrap();
    h.storage.put(&h.docs, "x.txt", b"x");
    let before = action_count(&h);
    let r = call(&h, &key, "files_delete", json!({"folder": "Docs", "path": "x.txt"})).await;
    assert!(r.is_error && r.text.contains("blocked"), "{}", r.text);
    assert_eq!(action_count(&h), before, "blocked calls are not queued");
    let visible: Vec<_> = h.engine.visible_tools(&CallContext::new(key.clone())).unwrap();
    assert!(!visible.iter().any(|t| t.def.name == "files_delete"), "blocked tools are not listed");

    h.engine.update_tool("files_list", &ToolSettingsPatch { enabled: Some(false), ..Default::default() }).unwrap();
    let r = call(&h, &key, "files_list", json!({"folder": "Docs"})).await;
    assert!(r.is_error && r.text.contains("disabled"));

    // system tools cannot be disabled; read tools have no approval policy
    assert!(
        h.engine
            .update_tool("flusso_action_status", &ToolSettingsPatch { enabled: Some(false), ..Default::default() })
            .is_err()
    );
    assert!(
        h.engine
            .update_tool("files_read", &ToolSettingsPatch { approval: Some(ToolApproval::Auto), ..Default::default() })
            .is_err()
    );
}

#[tokio::test]
async fn auto_rules_match_by_tool_key_and_resource() {
    let h = harness();
    h.set_wait(0);
    let (key, _) = h.key("Claude", exec_scopes());
    let (other, _) = h.key("Other", exec_scopes());
    let rule = h
        .store
        .create_auto_rule(&AutoRuleInput {
            tool: "files_write".into(),
            api_key_id: Some(key.id.clone()),
            resource_kind: Some(ResourceKind::Folder),
            resource_id: Some(h.docs.id.clone()),
            note: None,
            enabled: true,
        })
        .unwrap();
    let r = call(&h, &key, "files_write", write_args(&h, "r.txt", "x")).await;
    assert_eq!(status(&r), "done");
    assert_eq!(r.structured["decided_by"], format!("rule:{}", rule.id));
    assert_eq!(h.store.get_auto_rule(&rule.id).unwrap().hits, 1);

    // another key: no match
    assert_eq!(status(&call(&h, &other, "files_write", write_args(&h, "o.txt", "x")).await), "pending");
    // another tool: no match
    assert_eq!(status(&call(&h, &key, "files_mkdir", json!({"folder": "Docs", "path": "m"})).await), "pending");
    // disabled rule: no match
    h.store.set_auto_rule_enabled(&rule.id, false).unwrap();
    assert_eq!(status(&call(&h, &key, "files_write", write_args(&h, "r2.txt", "x")).await), "pending");
}

#[tokio::test]
async fn read_only_key_cannot_execute() {
    let h = harness();
    let (key, _) = h.key("Reader", ApiKeyScopes::default());
    let r = call(&h, &key, "files_write", write_args(&h, "x.txt", "x")).await;
    assert!(r.is_error && r.text.contains("read only"), "{}", r.text);
    assert_eq!(action_count(&h), 0);
    // reads still work
    assert!(!call(&h, &key, "files_list_roots", json!({})).await.is_error);
    let tools = h.engine.visible_tools(&CallContext::new(key)).unwrap();
    assert!(tools.iter().all(|t| !t.def.is_execute()));
}

#[tokio::test]
async fn out_of_scope_resources_are_refused_for_reads_and_writes() {
    let h = harness();
    let scopes = ApiKeyScopes {
        folders: Selector::Only(vec![h.docs.id.clone()]),
        mail_accounts: Selector::None,
        ..exec_scopes()
    };
    let (key, _) = h.key("Scoped", scopes);
    let roots = call(&h, &key, "files_list_roots", json!({})).await;
    assert_eq!(roots.structured["folders"].as_array().unwrap().len(), 1);
    let r = call(&h, &key, "files_list", json!({"folder": h.archive.id})).await;
    assert!(r.is_error && r.structured["error"]["code"] == "not_found", "{}", r.text);
    let r = call(&h, &key, "files_write", json!({"folder": "Archivio", "path": "x", "content": "x"})).await;
    assert!(r.is_error && r.structured["error"]["code"] == "not_found");

    let accounts = call(&h, &key, "mail_list_accounts", json!({})).await;
    assert!(accounts.structured["accounts"].as_array().unwrap().is_empty());
    let r = call(&h, &key, "mail_search", json!({"account": "Lavoro"})).await;
    assert!(r.is_error);
    let r =
        call(&h, &key, "mail_send", json!({"account": h.account.id, "to": ["a@b.it"], "subject": "s", "body": "b"}))
            .await;
    assert!(r.is_error);
    assert_eq!(action_count(&h), 0);
    assert!(h.mail.secrets.lock().unwrap().is_empty(), "no backend call for out-of-scope resources");
}

#[tokio::test]
async fn read_only_folder_refuses_writes_before_queuing() {
    let h = harness();
    let (key, _) = h.key("Claude", exec_scopes());
    for (tool, args) in [
        ("files_write", json!({"folder": "Archivio", "path": "x.txt", "content": "x"})),
        ("files_mkdir", json!({"folder": "Archivio", "path": "d"})),
        ("files_delete", json!({"folder": "Archivio", "path": "x.txt"})),
        ("files_move", json!({"folder": "Archivio", "from": "a", "to": "b"})),
    ] {
        let r = call(&h, &key, tool, args).await;
        assert!(r.is_error, "{tool}");
        assert_eq!(r.structured["error"]["code"], "read_only", "{tool}");
    }
    assert_eq!(action_count(&h), 0);
}

#[tokio::test]
async fn paused_server_refuses_tool_calls() {
    let h = harness();
    let (key, _) = h.key("Claude", exec_scopes());
    let st = h.engine.set_paused(true).unwrap();
    assert!(st.paused);
    for (tool, args) in [("files_list_roots", json!({})), ("files_mkdir", json!({"folder": "Docs", "path": "x"}))] {
        let r = call(&h, &key, tool, args).await;
        assert!(r.is_error);
        assert_eq!(r.structured["error"]["code"], "paused");
    }
    assert_eq!(action_count(&h), 0);
    h.engine.set_paused(false).unwrap();
    assert!(!call(&h, &key, "files_list_roots", json!({})).await.is_error);
}

#[tokio::test]
async fn unknown_or_hidden_tools_are_protocol_errors() {
    let h = harness();
    let (key, _) =
        h.key("MailOnly", ApiKeyScopes { tools: Selector::Tags(vec![TAG_EMAIL_ID.into()]), ..exec_scopes() });
    let ctx = CallContext::new(key);
    assert!(matches!(h.engine.call_tool(&ctx, "nope", json!({})).await, Err(CallError::UnknownTool(_))));
    assert!(matches!(h.engine.call_tool(&ctx, "files_list_roots", json!({})).await, Err(CallError::UnknownTool(_))));
    // system tools stay visible
    assert!(h.engine.call_tool(&ctx, "flusso_pending_actions", json!({})).await.is_ok());
    // tag filter hides tools outside it
    let filtered = CallContext::with_tag_filter(ctx.key.clone(), Some(vec![TAG_FILE_ID.into()]));
    assert!(matches!(
        h.engine.call_tool(&filtered, "mail_list_accounts", json!({})).await,
        Err(CallError::UnknownTool(_))
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_double_approve_executes_once() {
    let h = harness();
    h.set_wait(0);
    *h.storage.write_delay.lock().unwrap() = Duration::from_millis(150);
    let (key, _) = h.key("Claude", exec_scopes());
    let r = call(&h, &key, "files_write", write_args(&h, "once.txt", "x")).await;
    let id = r.structured["action_id"].as_str().unwrap().to_owned();
    let mut tasks = Vec::new();
    for _ in 0..8 {
        let engine = h.engine.clone();
        let id = id.clone();
        tasks.push(tokio::spawn(async move { engine.approve(&id, None).await }));
    }
    let mut ok = 0;
    for t in tasks {
        if t.await.unwrap().is_ok() {
            ok += 1;
        }
    }
    assert_eq!(ok, 1, "exactly one approver wins");
    assert_eq!(h.storage.writes(), 1, "executed exactly once");
    assert_eq!(h.store.get_action(&id).unwrap().status, ActionStatus::Done);

    // bulk approve with duplicates also runs each action once
    let r = call(&h, &key, "files_write", write_args(&h, "b1.txt", "x")).await;
    let id1 = r.structured["action_id"].as_str().unwrap().to_owned();
    let bulk = h.engine.approve_bulk(&[id1.clone(), id1.clone(), id.clone()]).await;
    assert_eq!(bulk.succeeded, vec![id1]);
    assert_eq!(bulk.failed.len(), 2);
    assert_eq!(h.storage.writes(), 2);
}

#[tokio::test]
async fn cancel_by_the_model_only_for_its_own_actions() {
    let h = harness();
    h.set_wait(0);
    let (key, _) = h.key("Claude", exec_scopes());
    let (other, _) = h.key("Other", exec_scopes());
    let r = call(&h, &key, "files_write", write_args(&h, "c.txt", "x")).await;
    let id = r.structured["action_id"].as_str().unwrap().to_owned();

    let pending = call(&h, &key, "flusso_pending_actions", json!({})).await;
    assert_eq!(pending.structured["count"], 1);
    assert_eq!(call(&h, &other, "flusso_pending_actions", json!({})).await.structured["count"], 0);

    let r = call(&h, &other, "flusso_cancel_action", json!({"action_id": id})).await;
    assert!(r.is_error && r.structured["error"]["code"] == "not_found");
    let r = call(&h, &other, "flusso_action_status", json!({"action_id": id})).await;
    assert!(r.is_error, "status of another key's action is not visible");

    let r = call(&h, &key, "flusso_cancel_action", json!({"action_id": id, "reason": "non serve più"})).await;
    assert!(!r.is_error, "{}", r.text);
    assert_eq!(status(&r), "cancelled");
    assert!(h.engine.approve(&id, None).await.is_err());
    let r = call(&h, &key, "flusso_cancel_action", json!({"action_id": id})).await;
    assert!(r.is_error);
}

#[tokio::test]
async fn expiry_wakes_waiters_and_stale_actions_fail_at_start() {
    let h = harness();
    let mut old = NewAction {
        api_key_id: None,
        api_key_name: None,
        tool: "files_mkdir".into(),
        args: json!({"folder": "Docs", "path": "x"}),
        summary: "old".into(),
        preview: None,
        resource_kind: Some(ResourceKind::Folder),
        resource_id: Some(h.docs.id.clone()),
        resource_label: Some("Docs".into()),
        expires_at: Some(now() - chrono::Duration::seconds(1)),
        decision: None,
    };
    let overdue = h.store.insert_action(&old).unwrap();
    let engine = h.engine.clone();
    let id = overdue.id.clone();
    let waiter = tokio::spawn(async move { engine.wait_for_final(&id, Duration::from_secs(20)).await.unwrap() });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(h.engine.approve(&overdue.id, None).await.is_err(), "overdue actions cannot be approved");
    h.engine.run_housekeeping().unwrap();
    let a = tokio::time::timeout(Duration::from_secs(5), waiter).await.expect("woken").unwrap();
    assert_eq!(a.status, ActionStatus::Expired);

    // an approved action left from a previous run fails at start instead of running silently
    old.expires_at = None;
    old.decision = Some(DecidedBy::Auto);
    let stale = h.store.insert_action(&old).unwrap();
    h.engine.start_at("127.0.0.1:0".parse().unwrap()).await.unwrap();
    let s = h.store.get_action(&stale.id).unwrap();
    assert_eq!(s.status, ActionStatus::Failed);
    assert!(s.error.unwrap().contains("interrupted"));
    h.engine.stop().await;
}

#[tokio::test]
async fn auto_approve_window_ends_in_housekeeping() {
    let h = harness();
    let mut rx = h.events.subscribe();
    h.store.set_auto_approve(flusso_core::models::AutoApprove::Until(now() - chrono::Duration::seconds(1))).unwrap();
    h.engine.run_housekeeping().unwrap();
    assert_eq!(h.store.get_settings().unwrap().approval.auto_all_until, flusso_core::models::AutoApprove::Off);
    let mut saw = false;
    while let Ok(ev) = rx.try_recv() {
        saw |= ev.name() == "settings-changed";
    }
    assert!(saw);
}

#[tokio::test]
async fn email_previews_and_execution() {
    let h = harness();
    h.set_wait(0);
    let (key, _) = h.key("Claude", exec_scopes());
    let r = call(
        &h,
        &key,
        "mail_send",
        json!({"account": "mario@example.com", "to": ["Anna <anna@example.com>"], "cc": ["c@example.com"],
               "subject": "Preventivo", "body": "Ecco il preventivo.", "body_html": "<p>Ciao<script>alert(1)</script></p>"}),
    )
    .await;
    assert_eq!(status(&r), "pending", "{}", r.text);
    let id = r.structured["action_id"].as_str().unwrap().to_owned();
    let a = h.store.get_action(&id).unwrap();
    assert!(a.summary.contains("Anna") && a.summary.contains("Preventivo"));
    match a.preview.unwrap() {
        ActionPreview::Email(p) => {
            assert_eq!(p.mode, EmailPreviewMode::New);
            assert_eq!(p.from.email, "mario@example.com");
            assert_eq!(p.to[0].email, "anna@example.com");
            assert_eq!(p.cc.len(), 1);
            assert!(p.body_text.contains("-- \nMario Rossi"), "signature appended");
            assert!(!p.body_html.unwrap().contains("script"), "HTML preview is sanitized");
        }
        other => panic!("{other:?}"),
    }
    h.engine.approve(&id, None).await.unwrap();
    let sent = h.mail.sent.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].subject, "Preventivo");
    assert!(sent[0].body_text.ends_with("Mario Rossi\nUfficio"));

    // reply preview carries the original subject and quote
    let r = call(&h, &key, "mail_reply", json!({"account": "Lavoro", "uid": 5, "body": "Grazie", "mode": "reply_all"}))
        .await;
    let a = h.store.get_action(r.structured["action_id"].as_str().unwrap()).unwrap();
    match a.preview.unwrap() {
        ActionPreview::Email(p) => {
            assert_eq!(p.mode, EmailPreviewMode::ReplyAll);
            assert_eq!(p.original_subject.as_deref(), Some("Original 5"));
            assert!(p.body_text.contains("> Hello"));
            assert_eq!(p.subject, "Re: Original 5");
        }
        other => panic!("{other:?}"),
    }

    // delete preview lists the messages and is marked destructive
    let r = call(&h, &key, "mail_delete", json!({"account": "Lavoro", "uids": [1, 2]})).await;
    let a = h.store.get_action(r.structured["action_id"].as_str().unwrap()).unwrap();
    match a.preview.unwrap() {
        ActionPreview::Operation(p) => {
            assert!(p.destructive);
            assert_eq!(p.items.len(), 2);
            assert!(p.items[0].contains("Original 1"));
        }
        other => panic!("{other:?}"),
    }

    // an account that cannot send
    let ro = h.store.create_mail_account(&mail_input("Info", "info@example.com", false)).unwrap();
    let r = call(&h, &key, "mail_send", json!({"account": ro.id, "to": ["a@b.it"], "subject": "s", "body": "b"})).await;
    assert!(r.is_error && r.text.contains("not allowed to send"));
    let r = call(&h, &key, "mail_save_draft", json!({"account": "Info", "subject": "s", "body": "b"})).await;
    assert_eq!(status(&r), "pending", "drafts are allowed");
    // invalid addresses are rejected up front
    let r = call(
        &h,
        &key,
        "mail_send",
        json!({"account": "Lavoro", "to": ["not an address"], "subject": "s", "body": "b"}),
    )
    .await;
    assert!(r.is_error && r.structured["error"]["code"] == "invalid_input");
}

#[tokio::test]
async fn file_write_overwrite_and_diff() {
    let h = harness();
    h.set_wait(0);
    let (key, _) = h.key("Claude", exec_scopes());
    h.storage.put(&h.docs, "doc.md", b"uno\ndue\n");
    let r = call(&h, &key, "files_write", write_args(&h, "doc.md", "uno\ntre\n")).await;
    assert!(r.is_error && r.structured["error"]["code"] == "already_exists", "{}", r.text);
    let r = call(
        &h,
        &key,
        "files_write",
        json!({"folder": "Docs", "path": "doc.md", "content": "uno\ntre\n", "overwrite": true}),
    )
    .await;
    let a = h.store.get_action(r.structured["action_id"].as_str().unwrap()).unwrap();
    match a.preview.unwrap() {
        ActionPreview::File(p) => {
            assert_eq!(p.operation, FilePreviewOp::Overwrite);
            assert_eq!(p.old_size, Some(8));
            let diff = p.diff.unwrap();
            assert!(diff.contains("-due") && diff.contains("+tre"), "{diff}");
        }
        other => panic!("{other:?}"),
    }
    // binary content: no diff
    let r = call(
        &h,
        &key,
        "files_write",
        json!({"folder": "Docs", "path": "img.bin", "content": "AAECAw==", "encoding": "base64"}),
    )
    .await;
    let a = h.store.get_action(r.structured["action_id"].as_str().unwrap()).unwrap();
    match a.preview.unwrap() {
        ActionPreview::File(p) => assert!(p.is_binary && p.diff.is_none() && p.new_size == 4),
        other => panic!("{other:?}"),
    }
    // path traversal is refused
    let r = call(&h, &key, "files_write", write_args(&h, "../../etc/passwd", "x")).await;
    assert!(r.is_error && r.structured["error"]["code"] == "path_escapes_root");
    let r = call(&h, &key, "files_read", json!({"folder": "Docs", "path": "/etc/passwd"})).await;
    assert!(r.is_error);
}

#[tokio::test]
async fn activity_never_contains_secrets_or_bodies() {
    let h = harness();
    h.set_wait(0);
    let (key, plaintext) = h.key("Claude", exec_scopes());
    call(&h, &key, "files_write", write_args(&h, "s.txt", "TOP-SECRET-CONTENT")).await;
    call(
        &h,
        &key,
        "mail_send",
        json!({"account": "Lavoro", "to": ["a@b.it"], "subject": "Hi", "body": "PRIVATE-BODY"}),
    )
    .await;
    call(&h, &key, "mail_list_folders", json!({"account": "Lavoro"})).await;
    let _ = h.engine.authenticate(Some("flusso_wrongwrongwrongwrongwrongwrongwrongwrong"));
    for id in h.pending_ids() {
        h.engine.approve(&id, None).await.unwrap();
    }
    let log = h.store.list_activity(&ActivityFilter { limit: Some(500), ..Default::default() }).unwrap();
    assert!(log.total >= 6);
    let dump = serde_json::to_string(&log.items).unwrap();
    for secret in ["TOP-SECRET-CONTENT", "PRIVATE-BODY", MAIL_PASSWORD, plaintext.as_str(), "wrongwrong"] {
        assert!(!dump.contains(secret), "activity leaks {secret}");
    }
    assert!(log.items.iter().any(|e| e.kind == ActivityKind::Auth && !e.ok));
    assert!(log.items.iter().any(|e| e.kind == ActivityKind::Execute && e.action_id.is_some() && e.ok));
    // the backend did receive the decrypted password
    assert!(h.mail.secrets.lock().unwrap().iter().all(|s| s == MAIL_PASSWORD));
}

#[tokio::test]
async fn rule_from_action_approves_it_and_future_calls() {
    let h = harness();
    h.set_wait(0);
    let (key, _) = h.key("Claude", exec_scopes());
    let r = call(&h, &key, "mail_set_flags", json!({"account": "Lavoro", "uids": [3], "seen": true})).await;
    let id = r.structured["action_id"].as_str().unwrap().to_owned();
    let out = h
        .engine
        .create_rule_from_action(&id, &RuleFromAction { same_key: true, same_resource: true, note: None })
        .await
        .unwrap();
    let rule = out.rule;
    assert_eq!(rule.api_key_id.as_deref(), Some(key.id.as_str()));
    assert_eq!(rule.resource_id.as_deref(), Some(h.account.id.as_str()));
    assert_eq!(out.action.status, ActionStatus::Done, "the final action is returned");
    assert_eq!(h.store.get_action(&id).unwrap().status, ActionStatus::Done);
    let r = call(&h, &key, "mail_set_flags", json!({"account": "Lavoro", "uids": [4], "flagged": true})).await;
    assert_eq!(status(&r), "done");
    assert_eq!(h.mail.flagged.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn guidelines_preview_and_connection_tests() {
    let h = harness();
    h.store
        .create_guideline(&GuidelineInput {
            title: "Tono".into(),
            body: "Dai del lei.".into(),
            scope: GuidelineScope::Global,
            enabled: true,
            tag_ids: vec![],
        })
        .unwrap();
    h.store
        .create_guideline(&GuidelineInput {
            title: "Nomi file".into(),
            body: "Usa date ISO nei nomi.".into(),
            scope: GuidelineScope::Tags,
            enabled: true,
            tag_ids: vec![TAG_FILE_ID.into()],
        })
        .unwrap();
    let p = h.engine.guidelines_preview(None, None).unwrap();
    assert!(p.instructions.contains("Dai del lei.") && p.instructions.contains("Usa date ISO"));
    let write = p.tools.iter().find(|t| t.tool == "files_write").unwrap();
    assert!(write.text.starts_with("Guidelines:") && write.text.contains("Nomi file"));
    assert!(!p.tools.iter().any(|t| t.tool.starts_with("mail_")));

    let (mail_key, _) =
        h.key("Mail", ApiKeyScopes { tools: Selector::Tags(vec![TAG_EMAIL_ID.into()]), ..exec_scopes() });
    let p = h.engine.guidelines_preview(Some(&mail_key.id), None).unwrap();
    assert!(p.instructions.contains("Dai del lei.") && !p.instructions.contains("Usa date ISO"));

    let ok = h.engine.test_mail_account(&h.account, None).await;
    assert!(ok.ok, "{}", ok.message);
    assert_eq!(h.store.get_mail_account(&h.account.id).unwrap().last_check_ok, Some(true));
    let bad = h.engine.test_mail_account(&h.account, Some("wrong")).await;
    assert!(!bad.ok && bad.error_code.as_deref() == Some("auth_failed"));
    assert!(h.engine.test_folder(&h.docs, None).await.ok);
    assert_eq!(h.engine.tools().unwrap().len(), 22);
}
