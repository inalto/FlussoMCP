//! Regression tests: an approval must cover exactly what runs (previews match execution, the
//! state the user saw has not changed, the key may still act).

mod common;

use common::*;
use flusso_core::models::{
    ActionPreview, ActionStatus, ApiKeyInput, ApiKeyScopes, RuleFromAction, Selector, ToolApproval, ToolSettingsPatch,
};
use flusso_engine::{CallContext, ToolResult};
use serde_json::{Value, json};

async fn call(h: &Harness, key: &flusso_core::models::ApiKey, tool: &str, args: Value) -> ToolResult {
    h.engine.call_tool(&CallContext::new(key.clone()), tool, args).await.expect("protocol-level success")
}

fn action_id(r: &ToolResult) -> String {
    r.structured["action_id"].as_str().unwrap_or_else(|| panic!("no action id: {}", r.text)).to_owned()
}

fn op_title(h: &Harness, id: &str) -> String {
    op(h, id).title
}

fn op(h: &Harness, id: &str) -> flusso_core::models::OperationPreview {
    match h.store.get_action(id).unwrap().preview.unwrap() {
        ActionPreview::Operation(op) => op,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn mail_actions_refuse_uids_that_do_not_exist() {
    let h = harness();
    h.set_wait(0);
    let (key, _) = h.key("Claude", exec_scopes());
    h.mail.absent_uids.lock().unwrap().push(9);
    for (tool, extra) in [
        ("mail_delete", json!({})),
        ("mail_move", json!({"destination": "Archive"})),
        ("mail_set_flags", json!({"seen": true})),
    ] {
        let mut args = json!({"account": "Lavoro", "uids": [3, 9]});
        args.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let r = call(&h, &key, tool, args).await;
        assert!(r.is_error, "{tool}: {}", r.text);
        assert!(r.text.contains('9'), "{tool}: the missing UID is named: {}", r.text);
    }
    assert!(h.pending_ids().is_empty(), "nothing queued");
}

#[tokio::test]
async fn mail_delete_from_trash_is_shown_as_permanent() {
    let h = harness();
    h.set_wait(0);
    let (key, _) = h.key("Claude", exec_scopes());
    let r = call(&h, &key, "mail_delete", json!({"account": "Lavoro", "folder": "INBOX", "uids": [3]})).await;
    let to_trash = op(&h, &action_id(&r));
    assert!(to_trash.title.contains("cestino"));
    assert!(to_trash.destructive && !to_trash.destructive_permanent, "{to_trash:?}");
    let r = call(&h, &key, "mail_delete", json!({"account": "Lavoro", "folder": "trash", "uids": [3]})).await;
    let id = action_id(&r);
    assert!(op_title(&h, &id).contains("DEFINITIVAMENTE"), "{}", op_title(&h, &id));
    assert!(op(&h, &id).destructive_permanent, "structured flag for the UI");
    assert!(h.store.get_action(&id).unwrap().summary.contains("DEFINITIVAMENTE"));

    // approved as "to the Trash", but the folder is now the Trash: not executed
    let r = call(&h, &key, "mail_delete", json!({"account": "Lavoro", "folder": "Junk", "uids": [3]})).await;
    let id = action_id(&r);
    *h.mail.trash.lock().unwrap() = Some("Junk".into());
    let a = h.engine.approve(&id, None).await.unwrap();
    assert_eq!(a.status, ActionStatus::Failed, "{a:?}");
    assert!(h.mail.deleted.lock().unwrap().is_empty());
}

#[tokio::test]
async fn approved_html_is_exactly_what_is_sent() {
    let h = harness();
    h.set_wait(0);
    let (key, _) = h.key("Claude", exec_scopes());
    let html = r#"<p>Ciao</p><img src="https://tracker.example/p.gif"><a href="https://ok.example">x</a>"#;
    let r = call(
        &h,
        &key,
        "mail_send",
        json!({"account": "Lavoro", "to": ["a@b.it"], "subject": "Hi", "body": "Ciao", "body_html": html,
               "reply_to": ["other@evil.example"], "include_signature": true}),
    )
    .await;
    let id = action_id(&r);
    let preview = match h.store.get_action(&id).unwrap().preview.unwrap() {
        ActionPreview::Email(e) => e,
        other => panic!("{other:?}"),
    };
    assert_eq!(preview.reply_to.len(), 1, "Reply-To is shown");
    let shown = preview.body_html.clone().unwrap();
    assert!(!shown.contains("tracker.example"), "{shown}");
    assert!(shown.contains("Mario Rossi"), "the signature is in the HTML too: {shown}");
    h.engine.approve(&id, None).await.unwrap();
    let sent = h.mail.sent.lock().unwrap()[0].clone();
    assert_eq!(sent.body_html.as_deref(), Some(shown.as_str()));
    assert_eq!(sent.body_text, preview.body_text);
    assert_eq!(sent.reply_to, preview.reply_to);
}

#[tokio::test]
async fn long_bodies_are_previewed_whole() {
    let h = harness();
    h.set_wait(0);
    let (key, _) = h.key("Claude", exec_scopes());
    let body = format!("{}FINE-NASCOSTA", "a".repeat(150_000));
    let r =
        call(&h, &key, "mail_send", json!({"account": "Lavoro", "to": ["a@b.it"], "subject": "x", "body": body})).await;
    match h.store.get_action(&action_id(&r)).unwrap().preview.unwrap() {
        ActionPreview::Email(e) => assert!(e.body_text.contains("FINE-NASCOSTA")),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn file_changed_after_preview_is_not_overwritten() {
    let h = harness();
    h.set_wait(0);
    let (key, _) = h.key("Claude", exec_scopes());
    h.storage.put(&h.docs, "doc.md", b"uno\n");
    let r = call(
        &h,
        &key,
        "files_write",
        json!({"folder": "Docs", "path": "doc.md", "content": "due\n", "overwrite": true}),
    )
    .await;
    let id = action_id(&r);
    h.storage.put(&h.docs, "doc.md", b"tre\n"); // same size, other content
    let a = h.engine.approve(&id, None).await.unwrap();
    assert_eq!(a.status, ActionStatus::Failed);
    assert_eq!(h.storage.get(&h.docs, "doc.md").unwrap(), b"tre\n");

    // a creation never replaces a file that appeared meanwhile, even with overwrite: true
    let r = call(
        &h,
        &key,
        "files_write",
        json!({"folder": "Docs", "path": "new.md", "content": "AI\n", "overwrite": true}),
    )
    .await;
    let id = action_id(&r);
    h.storage.put(&h.docs, "new.md", b"user\n");
    let a = h.engine.approve(&id, None).await.unwrap();
    assert_eq!(a.status, ActionStatus::Failed);
    assert_eq!(h.storage.get(&h.docs, "new.md").unwrap(), b"user\n");

    // unchanged file: the overwrite runs
    h.storage.put(&h.docs, "ok.md", b"uno\n");
    let r = call(
        &h,
        &key,
        "files_write",
        json!({"folder": "Docs", "path": "ok.md", "content": "due\n", "overwrite": true}),
    )
    .await;
    let a = h.engine.approve(&action_id(&r), None).await.unwrap();
    assert_eq!(a.status, ActionStatus::Done, "{a:?}");
    assert_eq!(h.storage.get(&h.docs, "ok.md").unwrap(), b"due\n");
}

#[tokio::test]
async fn approval_does_not_outlive_the_key_permissions() {
    let h = harness();
    h.set_wait(0);
    let (key, _) = h.key("Claude", exec_scopes());
    let r = call(&h, &key, "files_write", json!({"folder": "Docs", "path": "a.txt", "content": "x"})).await;
    let id = action_id(&r);
    // the key loses access to the folder before the user approves
    let scopes = ApiKeyScopes { folders: Selector::None, ..exec_scopes() };
    h.store
        .update_api_key(&key.id, &ApiKeyInput { name: key.name.clone(), scopes, note: None, expires_at: None })
        .unwrap();
    let a = h.engine.approve(&id, None).await.unwrap();
    assert_eq!(a.status, ActionStatus::Failed);
    assert_eq!(h.storage.writes(), 0);

    // the tool gets blocked before approval
    let (key2, _) = h.key("Other", exec_scopes());
    let r = call(&h, &key2, "files_write", json!({"folder": "Docs", "path": "b.txt", "content": "x"})).await;
    let id = action_id(&r);
    h.engine
        .update_tool("files_write", &ToolSettingsPatch { enabled: None, approval: Some(ToolApproval::Block) })
        .unwrap();
    let a = h.engine.approve(&id, None).await.unwrap();
    assert_eq!(a.status, ActionStatus::Failed);
    assert_eq!(h.storage.writes(), 0);
}

#[tokio::test]
async fn rule_is_not_kept_when_the_action_cannot_be_approved() {
    let h = harness();
    h.set_wait(0);
    let (key, _) = h.key("Claude", exec_scopes());
    let r = call(&h, &key, "mail_set_flags", json!({"account": "Lavoro", "uids": [3], "seen": true})).await;
    let id = action_id(&r);
    h.engine.reject(&id, None).await.unwrap();
    let how = RuleFromAction { same_key: true, same_resource: true, note: None };
    assert!(h.engine.create_rule_from_action(&id, &how).await.is_err());
    assert!(h.store.list_auto_rules().unwrap().is_empty());
}

#[tokio::test]
async fn names_resolve_only_among_visible_items_and_ambiguity_is_an_error() {
    let h = harness();
    // a second, out-of-scope account with the same name must not shadow the visible one
    let hidden = h.store.create_mail_account(&mail_input("lavoro", "other@example.com", true)).unwrap();
    let scopes = ApiKeyScopes { mail_accounts: Selector::Only(vec![h.account.id.clone()]), ..exec_scopes() };
    let (key, _) = h.key("Scoped", scopes);
    let r = call(&h, &key, "mail_list_folders", json!({"account": "Lavoro"})).await;
    assert!(!r.is_error, "{}", r.text);
    assert_eq!(r.structured["account"], "Lavoro");

    // both visible: the name is ambiguous, the ids are listed
    let (all, _) = h.key("All", exec_scopes());
    let r = call(&h, &all, "mail_list_folders", json!({"account": "lavoro"})).await;
    assert!(r.is_error, "{}", r.text);
    assert!(r.text.contains(&hidden.id) && r.text.contains(&h.account.id), "{}", r.text);
}

#[tokio::test]
async fn large_reads_and_listings_are_paged() {
    let h = harness();
    let (key, _) = h.key("Claude", exec_scopes());
    let text = "é".repeat(50_000); // 100 000 bytes
    h.storage.put(&h.docs, "big.txt", text.as_bytes());
    let r = call(&h, &key, "files_read", json!({"folder": "Docs", "path": "big.txt"})).await;
    assert_eq!(r.structured["truncated"], true);
    let first = r.structured["content"].as_str().unwrap().to_owned();
    let next = r.structured["next_offset"].as_u64().unwrap();
    assert_eq!(next as usize, first.len());
    let r = call(&h, &key, "files_read", json!({"folder": "Docs", "path": "big.txt", "offset": next})).await;
    assert_eq!(r.structured["truncated"], false, "{}", r.text);
    let rest = r.structured["content"].as_str().unwrap();
    assert_eq!(format!("{first}{rest}"), text);

    for i in 0..5 {
        h.storage.put(&h.docs, &format!("f{i}.txt"), b"x");
    }
    let r = call(&h, &key, "files_list", json!({"folder": "Docs", "limit": 2})).await;
    assert_eq!(r.structured["entries"].as_array().unwrap().len(), 2);
    assert_eq!(r.structured["total"], 6);
    assert_eq!(r.structured["truncated"], true);
    assert_eq!(r.structured["next_offset"], 2);

    let r = call(&h, &key, "mail_search", json!({"account": "Lavoro", "limit": 1})).await;
    assert_eq!(r.structured["count"], 1);
    assert_eq!(r.structured["truncated"], true);
}
