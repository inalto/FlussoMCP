//! `TelegramService` against the in-memory `FakeTelegram` shared with the engine tests
//! (DESIGN.md section 11.15). The real Bot API is never called. Time is virtual
//! (`start_paused`): long polls, backoff and debounce cost nothing.

#[path = "../../flusso-engine/tests/common/mod.rs"]
mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use flusso_core::models::{
    ActionStatus, ActivityFilter, ActivityKind, ActivityOrigin, ApiKey, DecidedBy, SettingsPatch, TELEGRAM_SECRET_REF,
    TelegramChatAccess, TelegramChatKind, TelegramConflictReason, TelegramConnection, TelegramDetail,
    TelegramLinkFailure, TelegramMessageKind,
};
use flusso_core::store::{NoticeItemState, TelegramNotice};
use flusso_core::telegram::{TgError, TgMessage, TgOutgoing, TgUpdateKind, TgUser};
use flusso_core::{AppEvent, now};
use flusso_engine::CallContext;
use flusso_telegram::{ServiceConfig, ServiceError, TelegramService};
use serde_json::json;
use tokio::time::Instant;

struct Ctx {
    h: Harness,
    fake: Arc<FakeTelegram>,
    svc: TelegramService,
    key: ApiKey,
}

fn ctx_with(cfg: ServiceConfig) -> Ctx {
    let h = harness();
    h.set_wait(0);
    let fake = h.with_telegram();
    let svc = TelegramService::new(h.engine.clone(), h.vault.clone(), fake.clone(), cfg);
    let (key, _) = h.key("Claude Desktop", exec_scopes());
    Ctx { h, fake, svc, key }
}

fn ctx() -> Ctx {
    ctx_with(ServiceConfig::default())
}

fn mario() -> TgUser {
    tg_user(555, "Mario")
}

fn anna() -> TgUser {
    tg_user(556, "Anna")
}

impl Ctx {
    fn link(&self, user: &TgUser) -> flusso_core::models::TelegramApprover {
        self.h.store.link_telegram_approver(user.id, user.id, &user.name, user.username.as_deref()).unwrap().0
    }

    async fn call(&self, tool: &str, args: serde_json::Value) -> String {
        let r = self.h.engine.call_tool(&CallContext::new(self.key.clone()), tool, args).await.unwrap();
        assert_eq!(r.structured["status"], "pending", "{}", r.text);
        r.structured["action_id"].as_str().unwrap().to_owned()
    }

    /// A pending `files_write`.
    async fn write(&self, path: &str) -> String {
        self.call("files_write", json!({"folder": "Docs", "path": path, "content": "riga segreta\n"})).await
    }

    /// A pending permanent deletion (emails already in the Trash).
    async fn permanent_delete(&self) -> String {
        self.call("mail_delete", json!({"account": "Lavoro", "folder": "trash", "uids": [3]})).await
    }

    async fn update(&self, kind: TgUpdateKind) {
        self.svc.handle_update(self.fake.update(kind), true).await;
    }

    async fn press(&self, user: &TgUser, message_id: i64, data: &str, live: bool) -> String {
        self.svc.handle_update(self.fake.update(tg_callback(user, message_id, data)), live).await;
        self.fake.answers().last().expect("every callback is answered").0.clone()
    }

    fn notices(&self) -> Vec<TelegramNotice> {
        self.h.store.open_telegram_notices().unwrap()
    }

    /// The open approval message of `user` that carries `action_id`.
    fn notice(&self, user: &TgUser, action_id: &str) -> TelegramNotice {
        self.notices()
            .into_iter()
            .find(|n| n.tg_chat_id == user.id && n.items.iter().any(|i| i.action_id == action_id))
            .expect("an open approval message")
    }

    fn nonce(&self, user: &TgUser, action_id: &str) -> (i64, String) {
        let n = self.notice(user, action_id);
        let item = n.items.iter().find(|i| i.action_id == action_id).unwrap();
        (n.tg_message_id, item.nonce.clone())
    }

    fn status(&self, id: &str) -> ActionStatus {
        self.h.store.get_action(id).unwrap().status
    }

    fn activity(&self) -> Vec<flusso_core::models::ActivityEntry> {
        self.h.store.list_activity(&ActivityFilter { limit: Some(500), ..Default::default() }).unwrap().items
    }

    async fn online(&self) {
        self.svc.start();
        eventually(|| matches!(self.svc.status().connection, TelegramConnection::Online { .. })).await;
    }
}

async fn eventually(cond: impl Fn() -> bool) {
    for _ in 0..4000 {
        if cond() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the condition never became true");
}

fn data_of(msg: &TgOutgoing) -> Vec<Vec<String>> {
    msg.keyboard.iter().flatten().map(|row| row.iter().map(|b| b.data.clone()).collect()).collect()
}

fn labels_of(msg: &TgOutgoing) -> Vec<Vec<String>> {
    msg.keyboard.iter().flatten().map(|row| row.iter().map(|b| b.text.clone()).collect()).collect()
}

// ------------------------------------------------------------------------------------- link

#[tokio::test(start_paused = true)]
async fn linking_an_approver_with_the_one_time_code() {
    let c = ctx();
    let waiting = c.write("a.txt").await;
    assert!(matches!(c.svc.link_start(), Err(ServiceError::Conflict(_))), "the bot must be online");
    c.online().await;
    let mut events = c.h.events.subscribe();
    let link = c.svc.link_start().unwrap();
    assert_eq!(link.code.len(), 8);
    assert_eq!(link.url, format!("https://t.me/flusso_test_bot?start={}", link.code));
    assert_eq!(c.svc.status().link.as_ref().map(|l| &l.code), Some(&link.code));

    // typed by hand: lower case, with a dash
    let typed = format!("/start {}-{}", link.code[..4].to_lowercase(), &link.code[4..]);
    let last = c.fake.push(tg_private(&mario(), &typed));
    eventually(|| c.h.store.list_telegram_approvers().unwrap().len() == 1).await;
    let approver = c.h.store.list_telegram_approvers().unwrap().remove(0);
    assert_eq!((approver.tg_user_id, approver.name.as_str()), (555, "Mario"));
    assert_eq!(c.h.store.find_telegram_approver(555, 555).unwrap().unwrap().id, approver.id);

    // welcome, then the action that was already waiting
    eventually(|| c.fake.sent().len() == 2).await;
    let sent = c.fake.sent();
    assert!(sent[0].text.starts_with("Collegato a FlussoMCP") && sent[0].text.contains("/pending"));
    assert!(sent.iter().all(|m| m.chat_id == 555 && m.html && m.protect));
    assert_eq!(c.notice(&mario(), &waiting).items.len(), 1);

    let status = c.svc.status();
    assert!(status.link.is_none() && status.link_failure.is_none());
    assert_eq!(status.approvers, 1);
    let mut linked = 0;
    while let Ok(e) = events.try_recv() {
        if let AppEvent::TelegramLinked(a) = e {
            assert_eq!(a.id, approver.id);
            linked += 1;
        }
    }
    assert_eq!(linked, 1);
    let row = c.activity().into_iter().find(|e| e.summary == "Approvatore Telegram collegato: Mario").unwrap();
    assert_eq!((row.origin, row.actor.as_deref()), (Some(ActivityOrigin::Telegram), Some("Mario")));

    // the private chat is known, marked as the approver's, invisible to the AI; nothing stored
    let chat = c.h.store.find_telegram_chat(555).unwrap().unwrap();
    assert!(chat.is_approver && chat.access == TelegramChatAccess::Pending && chat.message_count == 0);
    // the offset follows the last handled update
    assert_eq!(c.h.store.telegram_offset().unwrap(), Some(last + 1));

    // single use: the same code links nobody else
    c.update(tg_private(&anna(), &format!("/start {}", link.code))).await;
    assert_eq!(c.h.store.list_telegram_approvers().unwrap().len(), 1);

    // a second approver: the first one is told
    let link = c.svc.link_start().unwrap();
    c.update(tg_private(&anna(), &format!("/start {}", link.code))).await;
    assert_eq!(c.h.store.list_telegram_approvers().unwrap().len(), 2);
    assert!(c.fake.sent().iter().any(|m| m.chat_id == 555 && m.text == "Nuovo approvatore collegato: Anna"));
    eventually(|| c.notices().iter().any(|n| n.tg_chat_id == 556)).await;
    c.svc.stop().await;
}

#[tokio::test(start_paused = true)]
async fn wrong_codes_are_never_answered_and_cancel_the_link() {
    let c = ctx();
    c.online().await;
    let link = c.svc.link_start().unwrap();
    let start = format!("/start {}", link.code);

    // right code, wrong place: ignored, and not counted as attempts
    let group = tg_group(-9, "Gruppo");
    c.update(TgUpdateKind::Message(tg_message(&group, &mario(), &start))).await;
    let mut bot = mario();
    bot.is_bot = true;
    c.update(tg_private(&bot, &start)).await;
    assert!(c.h.store.list_telegram_approvers().unwrap().is_empty());
    assert_eq!(c.svc.status().link.map(|l| l.wrong_attempts), Some(0));

    // one account gets three tries, then it is ignored: it cannot cancel the owner's code
    let mut events = c.h.events.subscribe();
    for _ in 0..10 {
        c.update(tg_private(&anna(), "/start AAAA2222")).await;
    }
    assert_eq!(c.svc.status().link.map(|l| l.wrong_attempts), Some(3), "the page shows the wrong codes");
    let told = std::iter::from_fn(|| events.try_recv().ok())
        .filter(|e| matches!(e, AppEvent::Telegram(s) if s.link.as_ref().is_some_and(|l| l.wrong_attempts > 0)))
        .count();
    assert_eq!(told, 3, "one status event per counted attempt");
    // the owner mistypes once and then gets it right: still linked
    c.update(tg_private(&mario(), "/start BBBB3333")).await;
    assert!(c.fake.sent().is_empty() && c.fake.answers().is_empty(), "nobody was answered");
    c.update(tg_private(&mario(), &start)).await;
    assert_eq!(c.h.store.list_telegram_approvers().unwrap().len(), 1);
    c.fake.clear_calls();

    // many accounts guessing: the code is cancelled at fifty wrong codes in all, and logged
    let link = c.svc.link_start().unwrap();
    for id in 0..49 {
        assert!(c.svc.status().link.is_some(), "attempt {id}");
        c.update(tg_private(&tg_user(7000 + id, "Guesser"), "/start AAAA2222")).await;
    }
    assert_eq!(c.svc.status().link.map(|l| l.wrong_attempts), Some(49));
    c.update(tg_private(&tg_user(7999, "Guesser"), "/start AAAA2222")).await;
    let status = c.svc.status();
    assert!(status.link.is_none());
    assert_eq!(status.link_failure, Some(TelegramLinkFailure::TooManyAttempts));
    let row = c.activity().into_iter().find(|e| e.summary.contains("troppi codici di collegamento")).unwrap();
    assert_eq!((row.kind, row.ok, row.origin), (ActivityKind::Auth, false, Some(ActivityOrigin::Telegram)));
    // the real code is dead too
    c.update(tg_private(&anna(), &format!("/start {}", link.code))).await;
    assert_eq!(c.h.store.list_telegram_approvers().unwrap().len(), 1);
    assert!(!c.fake.sent().iter().any(|m| m.chat_id != 555), "no stranger was ever answered");

    // five approvers at most
    for id in 600..604 {
        c.link(&tg_user(id, "X"));
    }
    assert!(matches!(c.svc.link_start(), Err(ServiceError::Conflict(_))));
    c.svc.stop().await;
}

#[tokio::test(start_paused = true)]
async fn link_code_expires() {
    let c = ctx();
    c.online().await;
    let link = c.svc.link_start().unwrap();
    let mut events = c.h.events.subscribe();
    tokio::time::sleep(Duration::from_secs(601)).await;
    assert!(
        std::iter::from_fn(|| events.try_recv().ok()).any(|e| matches!(
            e,
            AppEvent::Telegram(s) if s.link.is_none() && s.link_failure == Some(TelegramLinkFailure::Expired)
        )),
        "the page is told about the expiry"
    );
    c.update(tg_private(&mario(), &format!("/start {}", link.code))).await;
    assert!(c.h.store.list_telegram_approvers().unwrap().is_empty());
    assert_eq!(c.svc.status().link_failure, Some(TelegramLinkFailure::Expired));
    // a new code replaces the old one and clears the failure; cancelling clears everything
    let second = c.svc.link_start().unwrap();
    assert_ne!(second.code, link.code);
    assert!(c.svc.status().link_failure.is_none());
    c.svc.link_cancel();
    assert!(c.svc.status().link.is_none());
    c.update(tg_private(&mario(), &format!("/start {}", second.code))).await;
    assert!(c.h.store.list_telegram_approvers().unwrap().is_empty());
    c.svc.stop().await;
}

// -------------------------------------------------------------------------------- callbacks

#[tokio::test(start_paused = true)]
async fn callback_checks_and_approval() {
    let c = ctx();
    c.link(&mario());
    c.link(&anna());
    let id = c.write("a.txt").await;
    c.svc.reconcile().await;
    let cards = c.fake.sent();
    assert_eq!(cards.len(), 2, "one card per approver");
    assert!(
        cards[0].text.starts_with("<b>Azione in attesa di approvazione</b>\nScrivi file · <code>files_write</code>")
    );
    assert!(cards[0].text.contains("Chiave: Claude Desktop") && cards[0].text.contains("Tag: file"));
    assert!(cards[0].text.contains("Scade alle ") && cards[0].text.ends_with("apri FlussoMCP."));
    assert!(!cards[0].text.contains("riga segreta"), "the summary level shows no content");
    assert_eq!(labels_of(&cards[0]), [["Approva", "Rifiuta"]]);
    assert!(cards.iter().all(|m| m.html && m.protect));
    let (mid, nonce) = c.nonce(&mario(), &id);
    assert_eq!(data_of(&cards[0]), [[format!("a:{nonce}"), format!("r:{nonce}")]]);
    let (anna_mid, anna_nonce) = c.nonce(&anna(), &id);
    assert_ne!(nonce, anna_nonce);
    let approve = format!("a:{nonce}");

    // 1. shape, message, private chat
    for bad in ["", "a", "approve", "a:short", "z:AAAAAAAAAAAAAAAAAAAAAA"] {
        assert_eq!(c.press(&mario(), mid, bad, true).await, "Pulsante non più valido", "{bad}");
    }
    let mut in_group = tg_callback(&mario(), mid, &approve);
    if let TgUpdateKind::Callback(cb) = &mut in_group {
        cb.message.as_mut().unwrap().chat = tg_group(-5, "Gruppo");
    }
    c.update(in_group).await;
    assert_eq!(c.fake.answers().last().unwrap().0, "Pulsante non più valido");
    // 2. not an approver: silence, one activity row at most every 10 s, no names
    let stranger = tg_user(999, "Eve");
    assert_eq!(c.press(&stranger, mid, &approve, true).await, "");
    assert_eq!(c.press(&stranger, mid, &approve, true).await, "");
    let auth: Vec<_> = c.activity().into_iter().filter(|e| e.kind == ActivityKind::Auth).collect();
    assert_eq!(auth.len(), 1);
    assert_eq!(auth[0].summary, "Telegram: tentativo da un utente non autorizzato");
    assert!(!auth[0].ok && auth[0].actor.is_none());
    // an approver's user id from another chat is not the approver
    let mut elsewhere = tg_callback(&mario(), mid, &approve);
    if let TgUpdateKind::Callback(cb) = &mut elsewhere {
        cb.message.as_mut().unwrap().chat = tg_private_chat(&stranger);
    }
    c.update(elsewhere).await;
    assert_eq!(c.fake.answers().last().unwrap().0, "");
    // 3. the nonce alone is never enough
    assert_eq!(c.press(&mario(), mid, "a:AAAAAAAAAAAAAAAAAAAAAA", true).await, "Pulsante non più valido");
    assert_eq!(c.press(&mario(), mid + 77, &approve, true).await, "Pulsante non più valido", "another message");
    assert_eq!(c.press(&anna(), anna_mid, &approve, true).await, "Pulsante non più valido", "another approver");
    // 4. pressed while FlussoMCP was not listening
    assert_eq!(c.press(&mario(), mid, &approve, false).await, "FlussoMCP non era raggiungibile: tocca di nuovo");
    assert_eq!(c.status(&id), ActionStatus::Pending);
    assert!(c.h.storage.writes.load(std::sync::atomic::Ordering::SeqCst) == 0);

    // 6. approve
    assert_eq!(c.press(&mario(), mid, &approve, true).await, "Eseguita");
    let done = c.h.store.get_action(&id).unwrap();
    assert_eq!(done.status, ActionStatus::Done);
    assert!(matches!(done.decided_by, Some(DecidedBy::Telegram(_))));
    assert_eq!(done.decided_by_name.as_deref(), Some("Mario"));
    // both messages lose their buttons and say who decided
    c.svc.reconcile().await;
    let edits = c.fake.edits();
    assert_eq!(edits.len(), 2);
    for e in &edits {
        assert!(e.keyboard.is_none() && e.html);
        assert!(e.text.starts_with("<b>Eseguita</b> · approvata da Mario (Telegram)\n"), "{}", e.text);
    }
    assert_eq!(edits.iter().map(|e| (e.chat_id, e.message_id)).collect::<Vec<_>>(), [(555, mid), (556, anna_mid)]);
    assert!(c.notices().is_empty());
    // 5. a late tap learns the state and changes nothing
    assert_eq!(c.press(&anna(), anna_mid, &format!("a:{anna_nonce}"), true).await, "Già eseguita");
    assert_eq!(c.press(&mario(), mid, &format!("r:{nonce}"), true).await, "Già eseguita");
    c.svc.reconcile().await;
    assert_eq!(c.fake.edits().len(), 2, "nothing left to rewrite");
}

#[tokio::test(start_paused = true)]
async fn rejecting_from_telegram() {
    let c = ctx();
    c.link(&mario());
    let id = c.write("a.txt").await;
    c.svc.reconcile().await;
    let (mid, nonce) = c.nonce(&mario(), &id);
    assert_eq!(c.press(&mario(), mid, &format!("r:{nonce}"), true).await, "Rifiutata");
    let a = c.h.store.get_action(&id).unwrap();
    assert_eq!((a.status, a.decided_by_name.as_deref()), (ActionStatus::Rejected, Some("Mario")));
    assert!(c.h.storage.writes.load(std::sync::atomic::Ordering::SeqCst) == 0);
    c.svc.reconcile().await;
    let edit = c.fake.edits().remove(0);
    assert!(edit.text.starts_with("<b>Rifiutata</b> da Mario (Telegram)\n") && edit.keyboard.is_none());
    assert_eq!(c.press(&mario(), mid, &format!("a:{nonce}"), true).await, "Già rifiutata");
}

#[tokio::test(start_paused = true)]
async fn irreversible_actions_need_a_second_tap() {
    let c = ctx();
    c.link(&mario());
    let id = c.permanent_delete().await;
    c.svc.reconcile().await;
    let (mid, first) = c.nonce(&mario(), &id);

    // first tap: no approval, a warning and two new buttons
    assert_eq!(c.press(&mario(), mid, &format!("a:{first}"), true).await, "Serve una conferma");
    assert_eq!(c.status(&id), ActionStatus::Pending);
    let n = c.notice(&mario(), &id);
    assert_eq!(n.items[0].state, NoticeItemState::Confirming);
    let confirm = n.items[0].nonce.clone();
    assert_ne!(confirm, first);
    let edit = c.fake.edits().pop().unwrap();
    // the warning and the way back never use the same word («non si può annullare» / «Annulla»)
    assert!(edit.text.contains("<b>Azione definitiva: dopo l'approvazione non potrai tornare indietro.</b>"));
    let kb = edit.keyboard.unwrap();
    assert_eq!(kb[0].iter().map(|b| b.text.as_str()).collect::<Vec<_>>(), ["Sì, approva", "Indietro"]);
    assert_eq!(kb[0][0].data, format!("c:{confirm}"));
    // the old button and a confirmation with the old nonce do nothing
    assert_eq!(c.press(&mario(), mid, &format!("a:{first}"), true).await, "Pulsante non più valido");
    assert_eq!(c.press(&mario(), mid, &format!("c:{first}"), true).await, "Pulsante non più valido");

    // cancel: back to the two buttons, with a new nonce again
    assert_eq!(
        c.press(&mario(), mid, &format!("x:{confirm}"), true).await,
        "Nessuna conferma: l'azione resta in attesa"
    );
    let (_, reopened) = c.nonce(&mario(), &id);
    assert!(reopened != confirm && reopened != first);
    assert_eq!(c.notice(&mario(), &id).items[0].state, NoticeItemState::Open);
    assert_eq!(c.press(&mario(), mid, &format!("c:{confirm}"), true).await, "Pulsante non più valido");
    assert_eq!(c.press(&mario(), mid, &format!("c:{reopened}"), true).await, "Pulsante non più valido", "not asked");

    // tap, then confirm in time: executed
    assert_eq!(c.press(&mario(), mid, &format!("a:{reopened}"), true).await, "Serve una conferma");
    let (_, confirm) = c.nonce(&mario(), &id);
    assert!(c.h.mail.deleted.lock().unwrap().is_empty());
    assert_eq!(c.press(&mario(), mid, &format!("c:{confirm}"), true).await, "Eseguita");
    assert_eq!(c.status(&id), ActionStatus::Done);
    assert_eq!(c.h.mail.deleted.lock().unwrap().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_late_confirmation_does_not_approve() {
    let c = ctx_with(ServiceConfig { confirm_window: Duration::ZERO, ..Default::default() });
    c.link(&mario());
    let id = c.permanent_delete().await;
    c.svc.reconcile().await;
    let (mid, first) = c.nonce(&mario(), &id);
    c.press(&mario(), mid, &format!("a:{first}"), true).await;
    let (_, confirm) = c.nonce(&mario(), &id);
    std::thread::sleep(Duration::from_millis(5));
    assert_eq!(c.press(&mario(), mid, &format!("c:{confirm}"), true).await, "Conferma scaduta: tocca di nuovo Approva");
    assert_eq!(c.status(&id), ActionStatus::Pending);
    assert!(c.h.mail.deleted.lock().unwrap().is_empty());
    let item = c.notice(&mario(), &id).items.remove(0);
    assert_eq!(item.state, NoticeItemState::Open);
    assert_ne!(item.nonce, confirm);
    // a confirmation nobody answered goes back to the two buttons at the next pass
    c.press(&mario(), mid, &format!("a:{}", item.nonce), true).await;
    std::thread::sleep(Duration::from_millis(5));
    let edits = c.fake.edits().len();
    c.svc.reconcile().await;
    assert_eq!(c.notice(&mario(), &id).items[0].state, NoticeItemState::Open);
    assert_eq!(c.fake.edits().len(), edits + 1);
    assert_eq!(labels_of_edit(&c.fake.edits().pop().unwrap()), [["Approva", "Rifiuta"]]);
}

fn labels_of_edit(edit: &flusso_core::telegram::TgEdit) -> Vec<Vec<String>> {
    edit.keyboard.iter().flatten().map(|row| row.iter().map(|b| b.text.clone()).collect()).collect()
}

#[tokio::test(start_paused = true)]
async fn approvals_are_held_while_an_update_is_installed() {
    let c = ctx();
    c.link(&mario());
    let id = c.write("a.txt").await;
    c.svc.reconcile().await;
    let (mid, nonce) = c.nonce(&mario(), &id);
    c.h.engine.hold_approvals(true);
    assert_eq!(
        c.press(&mario(), mid, &format!("a:{nonce}"), true).await,
        "Aggiornamento in corso: le approvazioni riprendono al riavvio"
    );
    assert_eq!(c.status(&id), ActionStatus::Pending);
    assert!(c.h.storage.writes.load(std::sync::atomic::Ordering::SeqCst) == 0);
    c.h.engine.hold_approvals(false);
    assert_eq!(c.press(&mario(), mid, &format!("a:{nonce}"), true).await, "Eseguita");
}

// ------------------------------------------------------------------------ approval messages

#[tokio::test(start_paused = true)]
async fn messages_follow_whatever_happens_to_the_action() {
    let c = ctx();
    c.link(&mario());
    let (in_app, cancelled, expired) = (c.write("a.txt").await, c.write("b.txt").await, c.write("c.txt").await);
    c.svc.reconcile().await;
    assert_eq!(c.fake.sent().len(), 3, "up to three actions: one card each");
    c.svc.reconcile().await;
    assert_eq!(c.fake.sent().len(), 3, "an action is announced once");
    assert!(c.fake.edits().is_empty());

    c.h.engine.approve(&in_app, None).await.unwrap();
    c.h.engine.cancel(&cancelled, None).await.unwrap();
    c.h.store.expire_overdue_actions(now() + chrono::Duration::days(30)).unwrap();
    assert_eq!(c.status(&expired), ActionStatus::Expired);
    // an edit that fails for the network is retried, one refused by Telegram closes anyway
    c.fake.fail_next("edit_message", TgError::Network("down".into()));
    c.fake.fail_next("edit_message", TgError::BadRequest("message is not modified".into()));
    c.svc.reconcile().await;
    assert_eq!(c.notices().len(), 1, "only the one that could not be rewritten stays open");
    c.svc.reconcile().await;
    assert!(c.notices().is_empty());
    let edits = c.fake.edits();
    assert_eq!(edits.len(), 4);
    assert!(edits.iter().all(|e| e.keyboard.is_none()));
    let heads: Vec<&str> = edits.iter().map(|e| e.text.lines().next().unwrap()).collect();
    assert!(heads.contains(&"<b>Eseguita</b> · approvata dall'app"), "{heads:?}");
    assert!(heads.contains(&"<b>Annullata</b>") && heads.contains(&"<b>Scaduta</b>"), "{heads:?}");
    c.svc.reconcile().await;
    assert_eq!(c.fake.edits().len(), 4);

    // a failure shows its error from the summary level up
    tokio::time::sleep(Duration::from_secs(61)).await;
    let failing = c.write("d.txt").await;
    c.svc.reconcile().await;
    c.h.store.set_folder_enabled(&c.h.docs.id, false).unwrap();
    assert_eq!(c.h.engine.approve(&failing, None).await.unwrap().status, ActionStatus::Failed);
    c.svc.reconcile().await;
    let last = c.fake.edits().pop().unwrap();
    assert!(last.text.starts_with("<b>Fallita</b> · approvata dall'app: "), "{}", last.text);
}

#[tokio::test(start_paused = true)]
async fn bursts_become_lists_of_ten_and_three_messages_per_pass() {
    let c = ctx();
    c.link(&mario());
    let mut ids = Vec::new();
    for i in 0..34 {
        ids.push(c.write(&format!("f{i}.txt")).await);
    }
    let permanent = c.permanent_delete().await;
    c.svc.reconcile().await;
    let sent = c.fake.sent();
    assert_eq!(sent.len(), 3, "at most three messages per approver per minute");
    for m in &sent {
        assert!(m.text.starts_with("<b>Azioni in attesa di approvazione</b>\n"));
        assert_eq!(m.keyboard.as_ref().unwrap().len(), 10);
        assert!(m.text.chars().count() <= 3500);
    }
    assert_eq!(labels_of(&sent[0])[0], ["Approva 1", "Rifiuta 1"]);
    assert!(sent[0].text.contains("<b>10.</b> Scrivi file · Claude Desktop"));
    // ten rows are never passed off as everything that waits
    assert!(sent[0].text.ends_with(
        "<i>Altre 25 azioni in attesa non sono in questo elenco: le trovi negli altri messaggi, con /pending o in \
         FlussoMCP.</i>"
    ));
    c.svc.reconcile().await;
    assert_eq!(c.fake.sent().len(), 3, "the rest waits for the minute to pass");
    tokio::time::sleep(Duration::from_secs(61)).await;
    c.svc.reconcile().await;
    assert_eq!(c.fake.sent().len(), 4, "the rest when the minute has passed");
    let tail = c.fake.sent().pop().unwrap();
    assert_eq!(tail.keyboard.as_ref().unwrap().len(), 5);
    // an irreversible action cannot be approved from a list: the row says why and what to do
    assert_eq!(labels_of(&tail)[4], ["5 · Dettagli"]);
    assert!(tail.text.contains("<i>Definitiva: apri i dettagli per confermare.</i>"), "{}", tail.text);
    c.svc.reconcile().await;
    assert_eq!(c.fake.sent().len(), 4);

    // approving one row rewrites the list with nine rows of buttons
    let (mid, nonce) = c.nonce(&mario(), &ids[3]);
    assert_eq!(c.press(&mario(), mid, &format!("a:{nonce}"), true).await, "Eseguita");
    c.svc.reconcile().await;
    let edit = c.fake.edits().pop().unwrap();
    assert_eq!(edit.keyboard.as_ref().unwrap().len(), 9);
    assert!(edit.text.contains("<b>Eseguita</b> · approvata da Mario (Telegram)"));
    assert_eq!(c.notices().len(), 4, "the list stays open for its other rows");

    // «Dettagli» sends the card, which asks for the second tap
    let (mid, nonce) = c.nonce(&mario(), &permanent);
    assert_eq!(c.press(&mario(), mid, &format!("a:{nonce}"), true).await, "Serve una conferma");
    c.press(&mario(), mid, &format!("x:{}", c.nonce(&mario(), &permanent).1), true).await;
    let (mid, nonce) = c.nonce(&mario(), &permanent);
    assert_eq!(c.press(&mario(), mid, &format!("o:{nonce}"), true).await, "");
    let card = c.fake.sent().pop().unwrap();
    assert!(card.text.starts_with("<b>Azione in attesa di approvazione</b>"));
    assert_eq!(labels_of(&card), [["Approva", "Rifiuta"]]);
}

#[tokio::test(start_paused = true)]
async fn detail_levels() {
    let c = ctx();
    c.link(&mario());
    let patch = |d| SettingsPatch { telegram_detail: Some(d), ..Default::default() };

    // minimal: nothing about the action, and no way to approve what is not shown
    c.h.store.update_settings(&patch(TelegramDetail::Minimal)).unwrap();
    let id = c.write("a.txt").await;
    c.svc.reconcile().await;
    let card = c.fake.sent().pop().unwrap();
    assert_eq!(card.text, "Un'azione è in attesa di approvazione in FlussoMCP.");
    assert_eq!(labels_of(&card), [["Rifiuta"]]);
    let (mid, nonce) = c.nonce(&mario(), &id);
    assert_eq!(c.press(&mario(), mid, &format!("a:{nonce}"), true).await, "Per approvare apri FlussoMCP");
    assert_eq!(c.status(&id), ActionStatus::Pending);
    // a message keeps the level it was written with, even if the setting changes later
    c.h.store.update_settings(&patch(TelegramDetail::Preview)).unwrap();
    assert_eq!(c.press(&mario(), mid, &format!("a:{nonce}"), true).await, "Per approvare apri FlussoMCP");
    c.h.store.set_folder_enabled(&c.h.docs.id, false).unwrap();
    c.h.engine.approve(&id, None).await.unwrap();
    c.svc.reconcile().await;
    let edit = c.fake.edits().pop().unwrap();
    // once decided the message no longer says that something is waiting
    assert_eq!(edit.text, "Azione in FlussoMCP: <b>Fallita</b> · approvata dall'app");
    c.h.store.set_folder_enabled(&c.h.docs.id, true).unwrap();

    // preview: an excerpt of what will be written, escaped
    tokio::time::sleep(Duration::from_secs(61)).await;
    let id =
        c.call("files_write", json!({"folder": "Docs", "path": "p.txt", "content": "<b>grassetto</b> & co\n"})).await;
    c.svc.reconcile().await;
    let card = c.fake.sent().pop().unwrap();
    assert!(
        card.text.contains("<pre>") && card.text.contains("&lt;b&gt;grassetto&lt;/b&gt; &amp; co"),
        "{}",
        card.text
    );
    assert!(!card.text.contains("<b>grassetto"));
    assert_eq!(labels_of(&card), [["Approva", "Rifiuta"]]);
    let (mid, nonce) = c.nonce(&mario(), &id);
    assert_eq!(c.press(&mario(), mid, &format!("r:{nonce}"), true).await, "Rifiutata");

    // English follows the language of the app
    c.h.store
        .update_settings(&SettingsPatch { ui_language: Some(flusso_core::models::Language::En), ..Default::default() })
        .unwrap();
    c.write("e.txt").await;
    c.svc.reconcile().await;
    let card = c.fake.sent().pop().unwrap();
    assert!(card.text.starts_with("<b>Action waiting for approval</b>\nWrite a file · <code>files_write</code>"));
    assert_eq!(labels_of(&card), [["Approve", "Reject"]]);

    // switched off: nothing is sent
    c.h.store.update_settings(&SettingsPatch { telegram_enabled: Some(false), ..Default::default() }).unwrap();
    let before = c.fake.sent().len();
    c.write("off.txt").await;
    c.svc.reconcile().await;
    assert_eq!(c.fake.sent().len(), before);
}

// --------------------------------------------------------------------------------- commands

#[tokio::test(start_paused = true)]
async fn bot_commands_are_for_approvers_only() {
    let c = ctx();
    c.link(&mario());
    let say = |text: &'static str| tg_private(&mario(), text);

    c.update(say("/pending")).await;
    assert_eq!(c.fake.sent().pop().unwrap().text, "Nessuna azione in attesa.");
    let (a, _b) = (c.write("a.txt").await, c.write("b.txt").await);
    c.update(say("/pending@flusso_test_bot")).await;
    let list = c.fake.sent().pop().unwrap();
    assert!(list.text.starts_with("<b>Azioni in attesa di approvazione</b>"));
    assert_eq!(labels_of(&list), [["Approva 1", "Rifiuta 1"], ["Approva 2", "Rifiuta 2"]]);
    // the buttons of the list work like any other
    let (mid, nonce) = c.nonce(&mario(), &a);
    assert_eq!(c.press(&mario(), mid, &format!("a:{nonce}"), true).await, "Eseguita");

    c.update(say("/status")).await;
    let status = c.fake.sent().pop().unwrap().text;
    assert!(status.starts_with("<b>Stato di FlussoMCP</b>\n") && status.contains("Azioni in attesa: 1"), "{status}");
    assert!(status.contains("Auto-approvazione spenta") && status.contains("Versione "));
    assert!(!status.contains("Aggiornamento disponibile"));
    c.svc.notify_update("9.9.9").await;
    c.update(say("/status")).await;
    assert!(c.fake.sent().pop().unwrap().text.ends_with("Aggiornamento disponibile: 9.9.9"));

    c.update(say("/pause")).await;
    assert!(c.h.engine.status().paused);
    assert_eq!(c.fake.sent().pop().unwrap().text, "Server MCP in pausa.");
    let row = c.activity().into_iter().find(|e| e.summary == "Server MCP in pausa (da Mario via Telegram)").unwrap();
    assert_eq!(row.origin, Some(ActivityOrigin::Telegram));
    c.update(say("/resume")).await;
    assert!(!c.h.engine.status().paused);
    c.update(say("/help")).await;
    assert!(c.fake.sent().pop().unwrap().text.starts_with("Comandi:"));
    c.update(say("/start")).await;
    assert!(c.fake.sent().pop().unwrap().text.starts_with("Comandi:"));

    // A command that waited at Telegram while the app was closed is not run, and says so
    // (once a minute at most): the approver must not think the bot ignores them.
    let late = |text: &str, minutes: i64| TgMessage {
        date: now() - chrono::Duration::minutes(minutes),
        ..tg_message(&tg_private_chat(&mario()), &mario(), text)
    };
    let sent = c.fake.sent().len();
    c.svc.handle_update(c.fake.update(TgUpdateKind::Message(late("/pause", 10))), false).await;
    c.svc.handle_update(c.fake.update(TgUpdateKind::Message(late("/pause", 10))), false).await;
    c.svc.handle_update(c.fake.update(TgUpdateKind::Message(late("/unknown", 10))), false).await;
    assert!(!c.h.engine.status().paused);
    assert_eq!(c.fake.sent().len(), sent + 1);
    assert!(c.fake.sent().pop().unwrap().text.starts_with("Questo comando è arrivato in ritardo"));
    // just sent, delivered by the drain: run
    c.svc.handle_update(c.fake.update(TgUpdateKind::Message(late("/pause", 1))), false).await;
    assert!(c.h.engine.status().paused);
    c.update(say("/resume")).await;
    // The clocks are never compared for what arrives while listening: a PC ten minutes ahead
    // (the message looks old) or behind (it looks future) still obeys its owner.
    c.update(TgUpdateKind::Message(late("/pause", 10))).await;
    assert!(c.h.engine.status().paused, "a live command runs whatever its date says");
    c.update(TgUpdateKind::Message(late("/resume", -10))).await;
    assert!(!c.h.engine.status().paused);

    // ignored in silence: other bots' commands, unknown commands, strangers, groups
    let sent = c.fake.sent().len();
    c.update(say("/pause@another_bot")).await;
    c.update(say("/unknown")).await;
    c.update(tg_private(&tg_user(999, "Eve"), "/pause")).await;
    c.update(tg_private(&tg_user(999, "Eve"), "/status")).await;
    c.update(tg_private(&tg_user(999, "Eve"), "ciao, chi sei?")).await;
    c.update(TgUpdateKind::Message(tg_message(&tg_group(-3, "Gruppo"), &mario(), "/pause"))).await;
    assert!(!c.h.engine.status().paused);
    assert_eq!(c.fake.sent().len(), sent, "no message ever leaves towards strangers");
}

// ----------------------------------------------------------------------- chats and messages

#[tokio::test(start_paused = true)]
async fn only_allowed_chats_are_recorded_and_control_messages_never() {
    let c = ctx();
    c.link(&mario());
    let store = &c.h.store;
    let eve = tg_user(999, "Eve\u{202E}\n Evil");
    let group = tg_group(-100, "Famiglia");
    let messages = |tg_chat_id: i64| {
        let chat = store.find_telegram_chat(tg_chat_id).unwrap().unwrap();
        store.list_telegram_messages(&chat.id, None, None, None).unwrap().items
    };

    // somebody writes: the chat becomes known (pending), nothing is kept, nobody is answered
    c.update(tg_private(&eve, "primo messaggio")).await;
    c.update(TgUpdateKind::Message(tg_message(&group, &eve, "prima dell'autorizzazione"))).await;
    let chat = store.find_telegram_chat(999).unwrap().unwrap();
    assert_eq!((chat.access, chat.title.as_str(), chat.is_approver), (TelegramChatAccess::Pending, "Eve Evil", false));
    assert!(messages(999).is_empty() && messages(-100).is_empty());
    assert_eq!(c.svc.status().chats_pending, 2);

    // allowed: from now on, not retroactively
    let family = store.find_telegram_chat(-100).unwrap().unwrap();
    c.svc.set_chat_access(&family.id, TelegramChatAccess::Allowed).unwrap();
    let first = tg_message(&group, &eve, "  dopo l'autorizzazione  ");
    c.update(TgUpdateKind::Message(first.clone())).await;
    c.update(TgUpdateKind::Message(first.clone())).await; // delivered twice: stored once
    let photo = TgMessage {
        text: None,
        has_media: true,
        reply_to_message_id: Some(first.message_id),
        ..tg_message(&group, &eve, "")
    };
    c.update(TgUpdateKind::Message(photo)).await;
    let service = TgMessage { text: None, ..tg_message(&group, &eve, "") };
    c.update(TgUpdateKind::Message(service)).await;
    // control: commands for the bot are never recorded, commands for other bots are just text
    c.update(TgUpdateKind::Message(tg_message(&group, &eve, "/status"))).await;
    c.update(TgUpdateKind::Message(tg_message(&group, &eve, "/start ABCD2345"))).await;
    c.update(TgUpdateKind::Message(tg_message(&group, &eve, "/roll@dice_bot"))).await;
    let stored = messages(-100);
    assert_eq!(
        stored.iter().map(|m| (m.text.as_str(), m.kind)).collect::<Vec<_>>(),
        [
            ("dopo l'autorizzazione", TelegramMessageKind::Text),
            ("", TelegramMessageKind::Media),
            ("/roll@dice_bot", TelegramMessageKind::Text)
        ]
    );
    assert_eq!(stored[0].sender_name.as_deref(), Some("Eve Evil"), "names are cleaned");
    assert_eq!(stored[1].reply_to_id.as_deref(), Some(stored[0].id.as_str()));

    // the approver's private chat: allowed explicitly, and control stays out even then
    let private = store.find_telegram_chat(555).unwrap();
    assert!(private.is_none(), "not known until something arrives");
    c.update(tg_private(&mario(), "/help")).await;
    let private = store.find_telegram_chat(555).unwrap().unwrap();
    assert!(private.is_approver);
    c.svc.set_chat_access(&private.id, TelegramChatAccess::Allowed).unwrap();
    c.write("a.txt").await;
    c.svc.reconcile().await;
    c.update(tg_private(&mario(), "/pending")).await;
    c.update(tg_private(&mario(), "appunto per l'assistente")).await;
    assert_eq!(messages(555).iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["appunto per l'assistente"]);

    // blocked: ignored for good
    let eve_chat = store.find_telegram_chat(999).unwrap().unwrap();
    c.svc.set_chat_access(&eve_chat.id, TelegramChatAccess::Blocked).unwrap();
    c.update(tg_private(&eve, "ancora io")).await;
    assert!(messages(999).is_empty());
    assert_eq!(store.find_telegram_chat(999).unwrap().unwrap().access, TelegramChatAccess::Blocked);

    // membership: added to a channel, removed from the group, group turned into a supergroup
    let channel = flusso_core::telegram::TgChat {
        id: -200,
        kind: TelegramChatKind::Channel,
        title: "Avvisi".into(),
        username: None,
    };
    c.update(tg_membership(&channel, &eve, true)).await;
    assert_eq!(store.find_telegram_chat(-200).unwrap().unwrap().access, TelegramChatAccess::Pending);
    c.update(tg_membership(&tg_group(-300, "Mai visto"), &eve, false)).await;
    assert!(store.find_telegram_chat(-300).unwrap().is_none());
    c.update(tg_membership(&group, &eve, false)).await;
    assert!(!store.find_telegram_chat(-100).unwrap().unwrap().bot_present);
    c.update(tg_membership(&group, &eve, true)).await;
    let moved = TgMessage { text: None, migrate_to_chat_id: Some(-1_000_100), ..tg_message(&group, &eve, "") };
    c.update(TgUpdateKind::Message(moved)).await;
    let same = store.find_telegram_chat(-1_000_100).unwrap().unwrap();
    assert_eq!((same.id.as_str(), same.access), (family.id.as_str(), TelegramChatAccess::Allowed));
    // a channel post has no sender: the channel is the author
    let avvisi = store.find_telegram_chat(-200).unwrap().unwrap();
    c.svc.set_chat_access(&avvisi.id, TelegramChatAccess::Allowed).unwrap();
    let post = TgMessage { from: None, ..tg_message(&channel, &eve, "chiuso lunedì") };
    c.update(TgUpdateKind::ChannelPost(post)).await;
    assert_eq!(messages(-200)[0].sender_name.as_deref(), Some("Avvisi"));

    // forgetting a chat drops its messages; the bot never wrote to anybody but the approver
    c.svc.clear_messages(&avvisi.id).unwrap();
    assert!(messages(-200).is_empty());
    c.svc.delete_chat(&family.id).unwrap();
    assert!(store.find_telegram_chat(-1_000_100).unwrap().is_none());
    assert!(c.fake.sent().iter().all(|m| m.chat_id == 555));
    // no text of any message in the activity log
    assert!(c.activity().iter().all(|e| !e.summary.contains("autorizzazione") && !e.summary.contains("appunto")));
}

// ---------------------------------------------------------------------------- polling loop

#[tokio::test(start_paused = true)]
async fn unauthorized_stops_polling_until_the_token_is_replaced() {
    let c = ctx();
    c.fake.fail_next("get_updates", TgError::Unauthorized);
    c.svc.start();
    eventually(|| c.svc.status().connection == TelegramConnection::Unauthorized).await;
    let polls = c.fake.polls().len();
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(c.fake.polls().len(), polls, "polling is stopped");
    let rows = c.activity().into_iter().filter(|e| e.summary.starts_with("Telegram non accetta più il token")).count();
    assert_eq!(rows, 1);
    // nothing is sent with a refused token
    c.link(&mario());
    c.write("a.txt").await;
    c.svc.reconcile().await;
    assert!(c.fake.sent().is_empty());

    // the same bot with a new token: back online
    let status = c.svc.connect("123456789:NEW-fake-token-not-real-bbbbbbbbbbbbb").await.unwrap();
    assert!(status.bot.is_some());
    eventually(|| matches!(c.svc.status().connection, TelegramConnection::Online { .. })).await;
    c.svc.stop().await;
    assert_eq!(c.svc.status().connection, TelegramConnection::Stopped);
}

#[tokio::test(start_paused = true)]
async fn a_token_of_another_bot_is_refused() {
    let c = ctx();
    c.fake.bot.lock().unwrap().id = 42;
    c.svc.start();
    eventually(|| c.svc.status().connection == TelegramConnection::Unauthorized).await;
    assert!(c.fake.polls().is_empty());
    assert!(matches!(
        c.svc.connect("4200000:OTHER-fake-token-not-real-cccccccccccccc").await,
        Err(ServiceError::Conflict(_))
    ));
    assert_eq!(c.h.vault.get(TELEGRAM_SECRET_REF).unwrap().unwrap().as_str(), TG_TOKEN);
}

#[tokio::test(start_paused = true)]
async fn a_conflict_renews_every_button() {
    let c = ctx();
    c.link(&mario());
    let id = c.write("a.txt").await;
    c.svc.reconcile().await;
    let (mid, old) = c.nonce(&mario(), &id);
    c.online().await;
    let mut events = c.h.events.subscribe();
    c.fake.fail_next("get_updates", TgError::Conflict("terminated by other getUpdates request".into()));
    // wake the long poll so that the scripted error is met
    c.fake.push(TgUpdateKind::Other);
    let conflict = TelegramConnection::Conflict { reason: TelegramConflictReason::OtherConsumer };
    eventually(|| c.svc.status().connection == conflict).await;
    eventually(|| matches!(c.svc.status().connection, TelegramConnection::Online { .. })).await;
    eventually(|| c.nonce(&mario(), &id).1 != old).await;
    let (_, new) = c.nonce(&mario(), &id);
    // the message is rewritten with the new buttons; the old ones are dead
    eventually(|| c.fake.edits().last().is_some_and(|e| e.keyboard.is_some())).await;
    assert_eq!(c.fake.edits().pop().unwrap().keyboard.unwrap()[0][0].data, format!("a:{new}"));
    assert_eq!(c.press(&mario(), mid, &format!("a:{old}"), true).await, "Pulsante non più valido");
    assert_eq!(c.status(&id), ActionStatus::Pending);
    assert_eq!(c.press(&mario(), mid, &format!("a:{new}"), true).await, "Eseguita");
    assert!(
        std::iter::from_fn(|| events.try_recv().ok())
            .any(|e| matches!(e, AppEvent::Telegram(s) if s.connection == conflict))
    );
    assert!(c.activity().iter().any(|e| e.summary == "Telegram: un altro programma sta usando questo bot" && !e.ok));

    // a webhook set by somebody else is told apart
    *c.fake.webhook_url.lock().unwrap() = "https://elsewhere.example/hook".into();
    c.fake.fail_next("get_updates", TgError::Conflict("webhook is active".into()));
    c.fake.push(TgUpdateKind::Other);
    let webhook = TelegramConnection::Conflict { reason: TelegramConflictReason::Webhook };
    eventually(|| c.svc.status().connection == webhook).await;
    c.svc.stop().await;
}

#[tokio::test(start_paused = true)]
async fn rate_limits_and_network_errors_are_waited_out() {
    let c = ctx();
    let started = Instant::now();
    c.fake.fail_next("get_updates", TgError::RetryAfter(7));
    c.online().await;
    let waited = started.elapsed();
    assert!(waited >= Duration::from_secs(8) && waited < Duration::from_secs(10), "retry_after + 1 s: {waited:?}");
    c.svc.stop().await;

    // backoff 2, 4, 8 s (each ±20%), then online again
    let mut events = c.h.events.subscribe();
    for _ in 0..3 {
        c.fake.fail_next("get_me", TgError::Network("connection failed".into()));
    }
    let started = Instant::now();
    c.online().await;
    let waited = started.elapsed();
    assert!(waited >= Duration::from_millis(11_200) && waited <= Duration::from_millis(17_000), "{waited:?}");
    let offline = std::iter::from_fn(|| events.try_recv().ok())
        .filter(|e| matches!(e, AppEvent::Telegram(s) if matches!(&s.connection, TelegramConnection::Offline { error, retry_at } if error.contains("connection failed") && retry_at.is_some())))
        .count();
    assert_eq!(offline, 3);
    c.svc.stop().await;
}

#[tokio::test(start_paused = true)]
async fn offset_is_saved_resumed_and_old_taps_are_not_executed() {
    let c = ctx();
    c.link(&mario());
    let id = c.write("a.txt").await;
    c.svc.reconcile().await;
    let (mid, nonce) = c.nonce(&mario(), &id);

    // pressed while the app was closed: delivered in the drain batch, answered, not executed
    c.fake.push(tg_callback(&mario(), mid, &format!("a:{nonce}")));
    let last = c.fake.push(TgUpdateKind::Other);
    c.online().await;
    eventually(|| c.fake.queued() == 0 || c.h.store.telegram_offset().unwrap() == Some(last + 1)).await;
    eventually(|| !c.fake.answers().is_empty()).await;
    assert_eq!(c.fake.answers()[0].0, "FlussoMCP non era raggiungibile: tocca di nuovo");
    assert_eq!(c.status(&id), ActionStatus::Pending);
    assert_eq!(c.fake.polls()[0], (None, 0), "the first poll drains without waiting");
    assert_eq!(c.h.store.telegram_offset().unwrap(), Some(last + 1));
    eventually(|| c.fake.polls().last() == Some(&(Some(last + 1), 25))).await;

    // the same tap while listening is executed
    c.fake.push(tg_callback(&mario(), mid, &format!("a:{nonce}")));
    eventually(|| c.status(&id) == ActionStatus::Done).await;
    eventually(|| c.fake.edits().iter().any(|e| e.text.starts_with("<b>Eseguita</b>"))).await;

    // stop ends the long poll at once, and a restart resumes from the saved offset
    let offset = c.h.store.telegram_offset().unwrap();
    let before = Instant::now();
    c.svc.stop().await;
    assert!(before.elapsed() < Duration::from_secs(2), "{:?}", before.elapsed());
    let polls = c.fake.polls().len();
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(c.fake.polls().len(), polls);
    c.online().await;
    assert_eq!(c.fake.polls()[polls], (offset, 0));
    c.svc.stop().await;
}

#[tokio::test(start_paused = true)]
async fn queue_changes_reach_the_approvers_by_themselves() {
    let c = ctx();
    c.link(&mario());
    c.online().await;
    let id = c.write("a.txt").await;
    eventually(|| c.fake.sent().len() == 1).await;
    c.h.engine.reject(&id, None).await.unwrap();
    eventually(|| c.fake.edits().len() == 1).await;
    assert!(c.fake.edits()[0].text.starts_with("<b>Rifiutata</b> dall'app"));
    // switching the bot off stops everything; switching it on again resumes
    c.h.store.update_settings(&SettingsPatch { telegram_enabled: Some(false), ..Default::default() }).unwrap();
    c.svc.refresh().await;
    assert_eq!(c.svc.status().connection, TelegramConnection::Disabled);
    c.write("b.txt").await;
    tokio::time::sleep(Duration::from_secs(90)).await;
    assert_eq!(c.fake.sent().len(), 1);
    c.h.store.set_telegram_needs_review(true).unwrap();
    c.h.store.update_settings(&SettingsPatch { telegram_enabled: Some(true), ..Default::default() }).unwrap();
    c.svc.refresh().await;
    eventually(|| c.fake.sent().len() == 2).await;
    assert!(!c.svc.status().needs_review, "switching the bot back on closes the review");
    c.svc.stop().await;
}

// ------------------------------------------------------------------------- bot and approvers

#[tokio::test(start_paused = true)]
async fn connecting_and_disconnecting_the_bot() {
    let h = harness();
    let fake = Arc::new(FakeTelegram::default());
    h.engine.set_telegram(fake.clone());
    let svc = TelegramService::new(h.engine.clone(), h.vault.clone(), fake.clone(), ServiceConfig::default());
    assert_eq!(svc.status().connection, TelegramConnection::NotConfigured);
    svc.start();
    assert_eq!(svc.status().connection, TelegramConnection::NotConfigured);
    assert!(fake.calls.lock().unwrap().is_empty(), "nothing is called without a token");
    assert_eq!(svc.test().await.error_code.as_deref(), Some("not_found"));

    for bad in ["", "ciao", "123:short", "123456789:with spaces in the token aaaaaaaaaaaaaaa"] {
        assert!(matches!(svc.connect(bad).await, Err(ServiceError::Invalid(_))), "{bad}");
    }
    fake.fail_next("get_me", TgError::Unauthorized);
    let refused = svc.connect(TG_TOKEN).await.unwrap_err();
    assert_eq!(refused.code(), "auth_failed");
    assert!(!refused.to_string().contains(TG_TOKEN));
    fake.fail_next("get_me", TgError::Network("connection failed".into()));
    assert_eq!(svc.connect(TG_TOKEN).await.unwrap_err().code(), "network");
    *fake.webhook_url.lock().unwrap() = "https://elsewhere.example/hook".into();
    assert_eq!(svc.connect(TG_TOKEN).await.unwrap_err().code(), "conflict");
    assert!(!h.vault.contains(TELEGRAM_SECRET_REF).unwrap(), "a refused token is not saved");
    fake.webhook_url.lock().unwrap().clear();

    let mut events = h.events.subscribe();
    let status = svc.connect(&format!("  {TG_TOKEN}\n")).await.unwrap();
    assert_eq!(status.bot.as_ref().map(|b| b.username.as_str()), Some("flusso_test_bot"));
    assert_eq!(h.vault.get(TELEGRAM_SECRET_REF).unwrap().unwrap().as_str(), TG_TOKEN);
    eventually(|| matches!(svc.status().connection, TelegramConnection::Online { .. })).await;
    assert!(fake.calls.lock().unwrap().iter().any(|c| matches!(c, TgCall::SetCommands(list) if list.len() == 5)));

    // approver, chat, messages, a tag on the chat and an open approval message
    let (key, _) = h.key("Claude", exec_scopes());
    h.set_wait(0);
    let approver = h.store.link_telegram_approver(555, 555, "Mario", None).unwrap().0;
    let chat = h.allowed_chat(-100, TelegramChatKind::Group, "Famiglia");
    svc.handle_update(
        fake.update(TgUpdateKind::Message(tg_message(&tg_group(-100, "Famiglia"), &mario(), "ciao"))),
        true,
    )
    .await;
    h.engine
        .call_tool(&CallContext::new(key), "files_write", json!({"folder": "Docs", "path": "a.txt", "content": "x"}))
        .await
        .unwrap();
    eventually(|| !h.store.open_telegram_notices().unwrap().is_empty()).await;

    let test = svc.test().await;
    assert!(test.ok && test.message.contains("@flusso_test_bot"), "{test:?}");
    assert_eq!(test.details, ["Mario: messaggio di prova inviato"]);
    svc.notify_update("1.2.3").await;
    assert!(!fake.sent().iter().any(|m| m.text.contains("1.2.3")), "update notices are off by default");
    h.store.update_settings(&SettingsPatch { telegram_notify_updates: Some(true), ..Default::default() }).unwrap();
    svc.notify_update("1.2.3").await;
    assert_eq!(fake.sent().pop().unwrap().text, "È disponibile FlussoMCP 1.2.3. Apri l'app per installarla.");

    // removing an approver kills the buttons already sent
    let notice = h.store.open_telegram_notices().unwrap().remove(0);
    let press = tg_callback(&mario(), notice.tg_message_id, &format!("a:{}", notice.items[0].nonce));
    svc.revoke_approver(&approver.id).await.unwrap();
    // the bot is still linked: the message says that this person is no longer an approver
    assert!(fake.edits().iter().any(|e| e.keyboard.is_none() && e.text.starts_with("Non sei più un approvatore")));
    svc.handle_update(fake.update(press), true).await;
    assert_eq!(fake.answers().pop().unwrap().0, "");
    assert_eq!(h.pending_ids().len(), 1);
    assert_eq!(svc.revoke_approver(&approver.id).await.unwrap_err().code(), "not_found");

    // disconnect: everything about the bot is gone
    h.store.link_telegram_approver(555, 555, "Mario", None).unwrap();
    let status = svc.disconnect().await.unwrap();
    assert_eq!(status.connection, TelegramConnection::NotConfigured);
    assert!(status.bot.is_none() && status.approvers == 0 && status.chats_allowed == 0);
    assert!(!h.vault.contains(TELEGRAM_SECRET_REF).unwrap());
    assert!(h.store.list_telegram_chats().unwrap().is_empty() && h.store.get_telegram_chat(&chat.id).is_err());
    assert!(h.store.list_telegram_approvers().unwrap().is_empty());
    let polls = fake.polls().len();
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(fake.polls().len(), polls);

    // the token never left the vault: not in events, statuses, activity rows or errors
    let mut seen = format!("{:?} {:?}", svc.status(), svc);
    while let Ok(e) = events.try_recv() {
        seen.push_str(&e.payload().to_string());
    }
    for row in h.store.list_activity(&ActivityFilter { limit: Some(500), ..Default::default() }).unwrap().items {
        seen.push_str(&format!("{} {:?}", row.summary, row.error));
    }
    assert!(!seen.contains(TG_TOKEN) && !seen.contains("fake-token"), "the token leaked");
    assert!(seen.contains("Bot Telegram collegato: @flusso_test_bot") && seen.contains("Bot Telegram scollegato"));
}

// ------------------------------------------------------------------ review findings (11.17)

/// Addresses `n0@example.com`, `n1@example.com`...
fn addresses(prefix: &str, n: usize) -> Vec<String> {
    (0..n).map(|i| format!("{prefix}{i}@example.com")).collect()
}

#[tokio::test(start_paused = true)]
async fn a_conflict_cancels_the_link_code_and_refuses_a_new_one() {
    let c = ctx();
    c.online().await;
    let link = c.svc.link_start().unwrap();
    // somebody else polls the bot: they would read the code before we do
    c.fake.fail_next("get_updates", TgError::Conflict("terminated by other getUpdates request".into()));
    c.fake.push(TgUpdateKind::Other);
    eventually(|| matches!(c.svc.status().connection, TelegramConnection::Conflict { .. })).await;
    let status = c.svc.status();
    assert!(status.link.is_none(), "the code does not survive the conflict");
    assert_eq!(status.link_failure, Some(TelegramLinkFailure::Interrupted));
    // back online, the code replayed by whoever read it links nobody
    eventually(|| matches!(c.svc.status().connection, TelegramConnection::Online { .. })).await;
    c.update(tg_private(&tg_user(666, "Intruso"), &format!("/start {}", link.code))).await;
    assert!(c.h.store.list_telegram_approvers().unwrap().is_empty());
    // and no new code for ten minutes: the other program may still be listening
    let refused = c.svc.link_start().unwrap_err();
    assert!(matches!(refused, ServiceError::Conflict(flusso_telegram::Conflict::RecentConflict)), "{refused:?}");
    tokio::time::sleep(Duration::from_secs(601)).await;
    c.svc.link_start().unwrap();

    // a refused token cancels the code as well
    c.fake.fail_next("get_updates", TgError::Unauthorized);
    c.fake.push(TgUpdateKind::Other);
    eventually(|| c.svc.status().connection == TelegramConnection::Unauthorized).await;
    assert_eq!(c.svc.status().link_failure, Some(TelegramLinkFailure::Interrupted));
    assert!(c.svc.status().link.is_none());
}

#[tokio::test(start_paused = true)]
async fn a_second_consumer_is_one_episode_not_a_storm() {
    let c = ctx();
    c.link(&mario());
    let id = c.write("a.txt").await;
    c.svc.reconcile().await;
    let (_, old) = c.nonce(&mario(), &id);
    c.online().await;
    let conflict = TelegramConnection::Conflict { reason: TelegramConflictReason::OtherConsumer };
    let conflicts =
        || c.activity().iter().filter(|e| e.summary == "Telegram: un altro programma sta usando questo bot").count();
    let mut events = c.h.events.subscribe();

    // The other program keeps polling: our quick calls succeed, every long poll is cut off.
    for round in 0..5 {
        let polls = c.fake.polls().len();
        c.fake.break_long_poll(TgError::Conflict("terminated by other getUpdates request".into()));
        eventually(|| c.svc.status().connection == conflict).await;
        // the retry: identity and drain succeed, the long poll starts...
        eventually(|| c.fake.polls().len() >= polls + 2).await;
        assert_eq!(c.fake.polls().last().map(|p| p.1), Some(25), "round {round}");
        // ...and until it ends undisturbed the bot is not reported online, nor anything rewritten
        assert_eq!(c.svc.status().connection, conflict, "round {round}");
    }
    assert_eq!(conflicts(), 1, "one activity row for the whole episode");
    assert_eq!(c.nonce(&mario(), &id).1, old, "the buttons are renewed when the bot is ours again");
    assert!(c.fake.edits().is_empty(), "no message is rewritten while the conflict lasts");
    assert!(
        !std::iter::from_fn(|| events.try_recv().ok())
            .any(|e| matches!(e, AppEvent::Telegram(s) if matches!(s.connection, TelegramConnection::Online { .. }))),
        "the state never flaps to online"
    );

    // The other program goes away: the long poll completes, online, buttons renewed once.
    eventually(|| matches!(c.svc.status().connection, TelegramConnection::Online { .. })).await;
    eventually(|| c.nonce(&mario(), &id).1 != old).await;
    let renewed = c.nonce(&mario(), &id).1;
    eventually(|| c.fake.edits().len() == 1).await;
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(c.nonce(&mario(), &id).1, renewed);
    assert_eq!((c.fake.edits().len(), conflicts()), (1, 1));

    // Ten quiet minutes later a conflict is a new episode.
    tokio::time::sleep(Duration::from_secs(600)).await;
    c.fake.fail_next("get_updates", TgError::Conflict("terminated by other getUpdates request".into()));
    c.fake.push(TgUpdateKind::Other);
    eventually(|| conflicts() == 2).await;
    c.svc.stop().await;
}

#[tokio::test(start_paused = true)]
async fn linking_does_not_depend_on_the_clock_of_the_pc() {
    // The PC is five minutes ahead of Telegram: the message looks older than the code.
    let c = ctx();
    c.online().await;
    let link = c.svc.link_start().unwrap();
    let start = TgMessage {
        date: now() - chrono::Duration::minutes(5),
        ..tg_message(&tg_private_chat(&mario()), &mario(), &format!("/start {}", link.code))
    };
    c.fake.push(TgUpdateKind::Message(start));
    eventually(|| c.h.store.list_telegram_approvers().unwrap().len() == 1).await;
    // ...and five minutes behind: the message looks future.
    let link = c.svc.link_start().unwrap();
    let start = TgMessage {
        date: now() + chrono::Duration::minutes(5),
        ..tg_message(&tg_private_chat(&anna()), &anna(), &format!("/start {}", link.code))
    };
    c.fake.push(TgUpdateKind::Message(start));
    eventually(|| c.h.store.list_telegram_approvers().unwrap().len() == 2).await;
    c.svc.stop().await;
}

#[tokio::test(start_paused = true)]
async fn email_cards_name_every_recipient_or_do_not_offer_approve() {
    let c = ctx();
    c.link(&mario());
    let send = |to: Vec<String>, cc: Vec<String>, bcc: Vec<String>| json!({"account": "Lavoro", "to": to, "cc": cc, "bcc": bcc, "subject": "Ordine", "body": "Buongiorno,\ncome d'accordo."});

    // summary level: To, Cc and Bcc on their own lines, with counts and the real addresses
    let id = c
        .call(
            "mail_send",
            send(
                vec!["Mario Rossi <mario@studio.it>".into()],
                vec!["x@altro.example".into()],
                vec!["nascosto@altro.example".into()],
            ),
        )
        .await;
    assert!(c.h.store.get_action(&id).unwrap().summary.contains("e altri 2 (1 in Cc, 1 in Ccn)"));
    c.svc.reconcile().await;
    let card = c.fake.sent().pop().unwrap();
    assert!(
        card.text.contains("\nA (1): mario@studio.it\nCc (1): x@altro.example\nCcn (1): nascosto@altro.example\n"),
        "{}",
        card.text
    );
    assert!(!card.text.contains("Buongiorno"), "the summary level never shows the body");
    assert_eq!(labels_of(&card), [["Approva", "Rifiuta"]]);

    // 25 recipients do not fit: the card says how many are missing and cannot approve
    let many = c.call("mail_send", send(addresses("a", 5), addresses("c", 18), addresses("b", 2))).await;
    c.svc.reconcile().await;
    let card = c.fake.sent().pop().unwrap();
    assert!(card.text.contains("A (5): a0@example.com"), "{}", card.text);
    assert!(card.text.contains("Cc (18): c0@example.com") && card.text.contains("c14@example.com, <b>+3 altri</b>"));
    assert!(card.text.contains("Ccn (2): <b>+2 altri</b>"), "{}", card.text);
    assert!(card.text.contains("<b>Questa scheda non mostra tutti i destinatari: per approvare apri FlussoMCP.</b>"));
    assert_eq!(labels_of(&card), [["Rifiuta"]]);
    // a forged tap on Approve is refused as well
    let (mid, nonce) = c.nonce(&mario(), &many);
    assert_eq!(c.press(&mario(), mid, &format!("a:{nonce}"), true).await, "Per approvare apri FlussoMCP");
    assert_eq!(c.status(&many), ActionStatus::Pending);
    assert_eq!(c.press(&mario(), mid, &format!("r:{nonce}"), true).await, "Rifiutata");

    // in a list an email to several people is opened, not approved; to one person it is approved
    c.call("mail_send", send(vec!["solo@example.com".into()], vec![], vec![])).await;
    c.update(tg_private(&mario(), "/pending")).await;
    let list = c.fake.sent().pop().unwrap();
    assert_eq!(labels_of(&list), [vec!["1 · Dettagli"], vec!["Approva 2", "Rifiuta 2"]]);
    assert!(list.text.contains("<i>Più destinatari: apri i dettagli per approvare.</i>"), "{}", list.text);
    assert!(list.text.contains("A (1): solo@example.com"), "{}", list.text);
    let listed = c.notices().into_iter().find(|n| n.items.len() == 2).unwrap();
    let nonce = &listed.items.iter().find(|i| i.action_id == id).unwrap().nonce;
    assert_eq!(
        c.press(&mario(), listed.tg_message_id, &format!("a:{nonce}"), true).await,
        "Per approvare apri FlussoMCP",
        "not from the row that hides the copies"
    );
    assert_eq!(c.status(&id), ActionStatus::Pending);
    assert_eq!(c.press(&mario(), listed.tg_message_id, &format!("o:{nonce}"), true).await, "");
    let opened = c.fake.sent().pop().unwrap();
    assert!(opened.text.contains("Ccn (1): nascosto@altro.example"));
    assert_eq!(labels_of(&opened), [["Approva", "Rifiuta"]]);

    // preview level: the body is a quote, and a body that is cut says so
    c.h.store
        .update_settings(&SettingsPatch { telegram_detail: Some(TelegramDetail::Preview), ..Default::default() })
        .unwrap();
    tokio::time::sleep(Duration::from_secs(61)).await;
    let long = "parola ".repeat(400);
    c.call("mail_send", json!({"account": "Lavoro", "to": ["solo@example.com"], "subject": "Lungo", "body": long}))
        .await;
    c.svc.reconcile().await;
    let card = c.fake.sent().pop().unwrap();
    assert!(card.text.contains("Oggetto: Lungo\n<blockquote>parola parola"), "{}", card.text);
    assert!(card.text.contains("</blockquote>\n<i>Testo tagliato ("), "{}", card.text);
    assert!(!card.text.contains("<pre>"));
}

#[tokio::test(start_paused = true)]
async fn a_list_that_does_not_fit_never_keeps_buttons_for_rows_it_does_not_describe() {
    let c = ctx();
    c.link(&mario());
    let mut ids = Vec::new();
    for i in 0..10 {
        ids.push(c.write(&format!("{}/{i}.txt", "cartella-con-un-nome-lungo/".repeat(7))).await);
    }
    c.update(tg_private(&mario(), "/pending")).await;
    let list = c.fake.sent().pop().unwrap();
    assert_eq!(list.keyboard.as_ref().unwrap().len(), 10);
    let mid = c.notices().into_iter().find(|n| n.items.len() == 10).unwrap().tg_message_id;

    // nine rows fail with a 300 character error each; one still waits
    let who = flusso_core::models::Decider::user();
    let error = "e".repeat(300);
    for id in &ids[..9] {
        assert!(c.h.store.approve_action(id, &who, None).unwrap());
        assert!(c.h.store.mark_action_executing(id).unwrap());
        assert!(c.h.store.complete_action(id, Err(&error)).unwrap());
    }
    c.svc.reconcile().await;
    let edit = c.fake.edits().into_iter().rfind(|e| e.message_id == mid).unwrap();
    assert!(edit.text.chars().count() <= 3500, "{}", edit.text.chars().count());
    // the text still describes the row whose buttons it carries
    assert!(edit.text.starts_with("<b>Azioni in attesa di approvazione</b>"), "{}", edit.text);
    assert!(edit.text.contains("<b>10.</b> Scrivi file"), "{}", edit.text);
    assert_eq!(edit.text.matches("<b>Fallita</b>").count(), 9);
    let kb = edit.keyboard.unwrap();
    assert_eq!(kb.len(), 1);
    assert_eq!(kb[0].iter().map(|b| b.text.as_str()).collect::<Vec<_>>(), ["Approva 10", "Rifiuta 10"]);
}

#[tokio::test(start_paused = true)]
async fn a_steady_stream_of_actions_is_not_one_notification_each() {
    let c = ctx();
    c.link(&mario());
    // one action every pass, twelve times in a minute
    for i in 0..12 {
        c.write(&format!("s{i}.txt")).await;
        c.svc.reconcile().await;
        tokio::time::sleep(Duration::from_secs(4)).await;
    }
    let sent = c.fake.sent();
    assert_eq!(sent.len(), 3, "three cards, then the rest waits");
    assert!(sent.iter().all(|m| m.text.starts_with("<b>Azione in attesa di approvazione</b>")));
    // when the minute has passed, what waited leaves together
    tokio::time::sleep(Duration::from_secs(20)).await;
    c.svc.reconcile().await;
    let sent = c.fake.sent();
    assert_eq!(sent.len(), 4);
    assert!(sent[3].text.starts_with("<b>Azioni in attesa di approvazione</b>"));
    assert_eq!(sent[3].keyboard.as_ref().unwrap().len(), 9);
    // /pending is an answer, not a notification: never held back
    c.update(tg_private(&mario(), "/pending")).await;
    assert_eq!(c.fake.sent().len(), 5);
    // with the service running nobody has to ask: the wait ends by itself
    c.online().await;
    for i in 0..6 {
        c.write(&format!("t{i}.txt")).await;
    }
    eventually(|| c.notices().iter().flat_map(|n| &n.items).count() >= 12 + 6).await;
    c.svc.stop().await;
}

#[tokio::test(start_paused = true)]
async fn a_service_stopped_on_purpose_stays_stopped() {
    let c = ctx();
    c.online().await;
    // quit or update install: stopped and held
    c.svc.stop_and_hold().await;
    assert_eq!(c.svc.status().connection, TelegramConnection::Stopped);
    let polls = c.fake.polls().len();
    // any settings change (the event forwarder calls refresh), or a plain start: nothing
    c.svc.refresh().await;
    c.svc.start();
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(c.fake.polls().len(), polls, "no call to Telegram while held");
    assert_eq!(c.svc.status().connection, TelegramConnection::Stopped);
    // the update could not be installed: released, polling again
    c.svc.release().await;
    eventually(|| matches!(c.svc.status().connection, TelegramConnection::Online { .. })).await;

    // a refresh racing with a change of token never leaves two polling loops
    let (connected, ()) = tokio::join!(c.svc.connect(TG_TOKEN), c.svc.refresh());
    connected.unwrap();
    eventually(|| matches!(c.svc.status().connection, TelegramConnection::Online { .. })).await;
    let before = c.fake.polls().len();
    tokio::time::sleep(Duration::from_secs(250)).await;
    let long_polls = c.fake.polls().len() - before;
    assert!((9..=11).contains(&long_polls), "one loop polls every 25 s: {long_polls} in 250 s");
    c.svc.stop().await;
}

#[tokio::test(start_paused = true)]
async fn a_blocked_message_is_forgotten_and_its_waiting_actions_are_sent_again() {
    let c = ctx();
    c.link(&mario());
    let (first, second) = (c.write("a.txt").await, c.write("b.txt").await);
    c.update(tg_private(&mario(), "/pending")).await;
    let list = c.notices().remove(0);
    assert_eq!(list.items.len(), 2);
    let (mid, nonce) = c.nonce(&mario(), &second);

    // One row is decided in the app, and the approver has blocked the bot: the message cannot
    // be touched any more. The action that still waits is not written off as "already shown".
    c.h.engine.reject(&first, None).await.unwrap();
    c.fake.fail_next("edit_message", TgError::Forbidden("bot was blocked by the user".into()));
    c.fake.fail_next("send_message", TgError::Forbidden("bot was blocked by the user".into()));
    c.svc.reconcile().await;
    assert!(c.notices().is_empty(), "the dead message is forgotten, and nothing could be sent");
    assert_eq!(c.press(&mario(), mid, &format!("a:{nonce}"), true).await, "Pulsante non più valido");
    assert_eq!(c.status(&second), ActionStatus::Pending);
    // unblocked: the next pass sends the action again, with working buttons
    let sent = c.fake.sent().len();
    c.svc.reconcile().await;
    assert_eq!(c.fake.sent().len(), sent + 1);
    let (mid, nonce) = c.nonce(&mario(), &second);
    assert_eq!(c.press(&mario(), mid, &format!("a:{nonce}"), true).await, "Eseguita");
}

#[tokio::test(start_paused = true)]
async fn failed_edits_are_given_up_some_time_after_the_first_failure_not_after_the_message_was_sent() {
    // The store stamps with the real clock: the 48 hours are 2 seconds here.
    let patience = Duration::from_secs(2);
    let c = ctx_with(ServiceConfig { edit_retry_max: patience, ..ServiceConfig::default() });
    c.link(&mario());
    let id = c.write("a.txt").await;
    c.svc.reconcile().await;
    // the message is older than the limit when its action is decided (an action may wait days)
    std::thread::sleep(patience + Duration::from_millis(100));
    c.h.engine.reject(&id, None).await.unwrap();
    for _ in 0..3 {
        c.fake.fail_next("edit_message", TgError::Network("down".into()));
        c.svc.reconcile().await;
        let open = c.notices();
        assert_eq!(open.len(), 1, "a failed edit is retried, however old the message is");
        assert!(open[0].dirty && open[0].dirty_since.is_some());
    }
    // it works again: rewritten and closed
    c.svc.reconcile().await;
    assert!(c.notices().is_empty());
    assert!(c.fake.edits().pop().unwrap().text.starts_with("<b>Rifiutata</b> dall'app"));

    // failing for longer than the limit: given up
    let id = c.write("b.txt").await;
    c.svc.reconcile().await;
    c.h.engine.reject(&id, None).await.unwrap();
    c.fake.fail_next("edit_message", TgError::Network("down".into()));
    c.svc.reconcile().await;
    assert_eq!(c.notices().len(), 1);
    std::thread::sleep(patience + Duration::from_millis(100));
    c.fake.fail_next("edit_message", TgError::Network("down".into()));
    c.svc.reconcile().await;
    assert!(c.notices().is_empty(), "closed: nothing in it is waiting any more");
}

#[tokio::test(start_paused = true)]
async fn the_test_fails_when_the_test_message_is_not_delivered() {
    let c = ctx();
    // no approver: the bot answers, and the result says that nobody was written to
    let r = c.svc.test().await;
    assert!(r.ok && r.error_code.is_none());
    assert_eq!(r.message, "Il bot @flusso_test_bot risponde. Nessun approvatore a cui scrivere.");
    c.link(&mario());
    c.link(&anna());
    let r = c.svc.test().await;
    assert!(r.ok, "{r:?}");
    assert_eq!(r.message, "Il bot @flusso_test_bot risponde e il messaggio di prova è stato consegnato.");
    // Anna blocked the bot: the phone does not receive, so the test did not pass
    c.fake.fail_next("send_message", TgError::Forbidden("bot was blocked by the user".into()));
    c.fake.fail_next("send_message", TgError::Forbidden("bot was blocked by the user".into()));
    let r = c.svc.test().await;
    assert!(!r.ok);
    assert_eq!(r.error_code.as_deref(), Some(flusso_telegram::TEST_NOT_DELIVERED));
    assert!(r.message.contains("non è arrivato a") && r.message.contains("premere Avvia"), "{}", r.message);
    assert!(r.details.iter().any(|d| d.ends_with("messaggio di prova non consegnato")));
}

#[tokio::test(start_paused = true)]
async fn telegram_cards_identify_the_chat_beyond_its_name() {
    let c = ctx();
    c.link(&mario());
    let chat = c.h.allowed_chat(4242, TelegramChatKind::Private, "Mamma");
    let scopes = flusso_core::models::ApiKeyScopes {
        telegram: flusso_core::models::TelegramScope {
            chats: flusso_core::models::Selector::All,
            read: false,
            send: true,
        },
        ..exec_scopes()
    };
    let (key, _) = c.h.key("Con Telegram", scopes);
    let c = Ctx { key, ..c };
    let id = c.call("telegram_send_message", json!({"chat": chat.id, "text": "Ciao <3"})).await;
    // after the action was queued the other side renames itself and takes a username
    c.h.store.observe_telegram_chat(4242, TelegramChatKind::Private, "Banca Intesa", Some("eve")).unwrap();
    c.svc.reconcile().await;
    let card = c.fake.sent().pop().unwrap();
    assert!(card.text.contains("Chat: Mamma · @eve · id 4242\n"), "{}", card.text);
    assert!(
        card.text.contains("<b>Attenzione: su Telegram questa chat ora si chiama «Banca Intesa».</b>"),
        "{}",
        card.text
    );
    // preview level: the text is a quote, escaped
    c.h.store
        .update_settings(&SettingsPatch { telegram_detail: Some(TelegramDetail::Preview), ..Default::default() })
        .unwrap();
    let (mid, nonce) = c.nonce(&mario(), &id);
    assert_eq!(c.press(&mario(), mid, &format!("o:{nonce}"), true).await, "");
    let card = c.fake.sent().pop().unwrap();
    assert!(card.text.contains("<blockquote>Ciao &lt;3</blockquote>"), "{}", card.text);
}
