//! End-to-end tests of `ImapSmtpBackend` against the in-process fake IMAP/SMTP servers.
//!
//! These prove the protocol plumbing (commands, parsing, folder handling, MIME on the wire).
//! They do not replace testing against real providers, which is not done here.

mod common;

use common::*;
use flusso_core::backend::{
    BackendError, FlagChange, MailBackend, MailQuery, OutgoingMail, ReadMailOptions, ReplyMode, ReplyRequest,
    SpecialUse,
};
use flusso_core::models::{MailAccount, MailAddress, MailSecurity};
use flusso_mail::ImapSmtpBackend;

const MSG_ALICE: &str = "From: Alice <alice@example.org>\r\nTo: me@example.com\r\nSubject: Fattura dicembre\r\n\
Date: Tue, 15 Dec 2026 10:30:00 +0100\r\nMessage-ID: <m1@example.org>\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n\
Ciao, in allegato la fattura.\r\nSaluti, Alice\r\n";
const MSG_BOB: &str = "From: Bob <bob@example.org>\r\nTo: me@example.com, dave@example.org\r\nCc: carol@example.org\r\n\
Subject: Riunione\r\nDate: Wed, 16 Dec 2026 08:00:00 +0000\r\nMessage-ID: <m2@example.org>\r\n\
In-Reply-To: <m0@example.org>\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nDomani alle 10?\r\n";
const MSG_MARIO: &str = "From: Mario <mario@example.org>\r\nTo: me@example.com\r\nSubject: Contratto\r\n\
Date: Thu, 17 Dec 2026 09:00:00 +0000\r\nMessage-ID: <m3@example.org>\r\nMIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"B\"\r\n\r\n--B\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n\
Vedi il contratto.\r\n--B\r\nContent-Type: application/pdf; name=\"c.pdf\"\r\nContent-Disposition: attachment; filename=\"c.pdf\"\r\n\
Content-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQK\r\n--B--\r\n";

struct Env {
    backend: ImapSmtpBackend,
    account: MailAccount,
    imap: SharedImap,
    smtp: SharedSmtp,
}

async fn env() -> Env {
    let imap = new_imap_state();
    {
        let mut st = imap.lock().unwrap();
        st.add("INBOX", &[], MSG_ALICE);
        st.add("INBOX", &["\\Seen"], MSG_BOB);
        st.add("INBOX", &[], MSG_MARIO);
    }
    let smtp: SharedSmtp = Default::default();
    let imap_port = spawn_imap(imap.clone()).await;
    let smtp_port = spawn_smtp(smtp.clone()).await;
    let ts = flusso_core::now();
    let account = MailAccount {
        id: "acc1".into(),
        name: "Test".into(),
        email: "me@example.com".into(),
        display_name: Some("Me Myself".into()),
        username: "me@example.com".into(),
        imap_host: "127.0.0.1".into(),
        imap_port,
        imap_security: MailSecurity::None,
        smtp_host: "127.0.0.1".into(),
        smtp_port,
        smtp_security: MailSecurity::None,
        secret_ref: None,
        signature: Some("Me\nExample Inc.".into()),
        can_send: true,
        enabled: true,
        last_check_at: None,
        last_check_ok: None,
        last_check_error: None,
        created_at: ts,
        updated_at: ts,
        tag_ids: vec![],
    };
    Env { backend: ImapSmtpBackend::new(), account, imap, smtp }
}

fn addr(email: &str) -> MailAddress {
    MailAddress { name: None, email: email.into() }
}

fn query() -> MailQuery {
    MailQuery { limit: 10, ..Default::default() }
}

#[tokio::test]
async fn test_connection_reports_imap_and_smtp() {
    let e = env().await;
    let r = e.backend.test_connection(&e.account, PASSWORD).await.unwrap();
    assert_eq!(r.details.len(), 2, "{:?}", r.details);
    assert!(r.details[0].starts_with("IMAP ok (senza cifratura): 3 messaggi in INBOX"), "{:?}", r.details);
    assert!(r.details[0].contains("MOVE"), "{:?}", r.details);
    assert!(r.details[1].starts_with("SMTP ok"), "{:?}", r.details);
}

#[tokio::test]
async fn wrong_password_is_an_auth_failure() {
    let e = env().await;
    let err = e.backend.list_folders(&e.account, "wrong").await.unwrap_err();
    assert!(matches!(err, BackendError::AuthFailed(_)), "{err:?}");
    let err = e.backend.test_connection(&e.account, "wrong").await.unwrap_err();
    assert!(matches!(err, BackendError::AuthFailed(_)), "{err:?}");
    let err = e.backend.list_folders(&e.account, "").await.unwrap_err();
    assert!(matches!(err, BackendError::Secret(_)), "{err:?}");
    // the password never shows up in the protocol log of the fake server
    assert!(e.imap.lock().unwrap().log.iter().all(|l| !l.contains("wrong")));
}

#[tokio::test]
async fn unreachable_server_is_a_network_error() {
    let e = env().await;
    let mut acc = e.account.clone();
    acc.imap_port = 1; // nothing listens there
    let err = e.backend.list_folders(&acc, PASSWORD).await.unwrap_err();
    assert!(matches!(err, BackendError::Network(_) | BackendError::Timeout(_)), "{err:?}");
}

#[tokio::test]
async fn lists_folders_with_special_use_and_counts() {
    let e = env().await;
    let folders = e.backend.list_folders(&e.account, PASSWORD).await.unwrap();
    assert_eq!(folders[0].name, "INBOX");
    assert_eq!(folders[0].special_use, Some(SpecialUse::Inbox));
    assert_eq!(folders[0].total, Some(3));
    assert_eq!(folders[0].unseen, Some(2));
    let find = |n: &str| folders.iter().find(|f| f.name == n).unwrap();
    assert_eq!(find("Sent").special_use, Some(SpecialUse::Sent));
    assert_eq!(find("Drafts").special_use, Some(SpecialUse::Drafts));
    assert_eq!(find("Trash").special_use, Some(SpecialUse::Trash));
    assert_eq!(find("Archive").special_use, Some(SpecialUse::Archive));
}

#[tokio::test]
async fn search_returns_newest_first_with_summaries() {
    let e = env().await;
    let all = e.backend.search(&e.account, PASSWORD, &query()).await.unwrap();
    assert_eq!(all.iter().map(|m| m.uid).collect::<Vec<_>>(), vec![3, 2, 1]);
    let alice = all.iter().find(|m| m.uid == 1).unwrap();
    assert_eq!(alice.subject, "Fattura dicembre");
    assert_eq!(alice.from.as_ref().unwrap().email, "alice@example.org");
    assert!(!alice.seen);
    assert_eq!(alice.message_id.as_deref(), Some("<m1@example.org>"));
    assert!(all.iter().find(|m| m.uid == 2).unwrap().seen);
    assert!(all.iter().find(|m| m.uid == 3).unwrap().has_attachments);
    assert!(!alice.has_attachments);

    let mut q = query();
    q.unseen_only = true;
    let unseen = e.backend.search(&e.account, PASSWORD, &q).await.unwrap();
    assert_eq!(unseen.iter().map(|m| m.uid).collect::<Vec<_>>(), vec![3, 1]);

    let mut q = query();
    q.from = Some("bob".into());
    let bob = e.backend.search(&e.account, PASSWORD, &q).await.unwrap();
    assert_eq!(bob.len(), 1);
    assert_eq!(bob[0].subject, "Riunione");

    let mut q = query();
    q.limit = 2;
    assert_eq!(e.backend.search(&e.account, PASSWORD, &q).await.unwrap().len(), 2);
}

#[tokio::test]
async fn search_text_cannot_inject_commands() {
    let e = env().await;
    let mut q = query();
    q.text = Some("x\" ALL\r\nA9 DELETE INBOX\r\nA10 SEARCH TEXT \"".into());
    let err = e.backend.search(&e.account, PASSWORD, &q).await.unwrap_err();
    assert!(matches!(err, BackendError::InvalidInput(_)), "{err:?}");
    let mut q = query();
    q.text = Some("quote \" and backslash \\ inside".into());
    let found = e.backend.search(&e.account, PASSWORD, &q).await.unwrap();
    assert!(found.is_empty());
    let log = e.imap.lock().unwrap().log.clone();
    assert!(!log.iter().any(|l| l.contains("DELETE")), "{log:?}");
    assert!(log.iter().any(|l| l.contains(r#"TEXT "quote \" and backslash \\ inside""#)), "{log:?}");
}

#[tokio::test]
async fn unknown_folder_is_not_found() {
    let e = env().await;
    let mut q = query();
    q.folder = Some("Nope".into());
    let err = e.backend.search(&e.account, PASSWORD, &q).await.unwrap_err();
    assert!(matches!(err, BackendError::NotFound(_)), "{err:?}");
    // aliases and case differences resolve
    let mut q = query();
    q.folder = Some("sent".into());
    assert!(e.backend.search(&e.account, PASSWORD, &q).await.unwrap().is_empty());
}

#[tokio::test]
async fn read_parses_the_message_without_changing_flags() {
    let e = env().await;
    let m = e.backend.read(&e.account, PASSWORD, "INBOX", 3, &ReadMailOptions::default()).await.unwrap();
    assert_eq!(m.summary.subject, "Contratto");
    assert!(m.body_text.as_deref().unwrap().contains("Vedi il contratto."));
    assert_eq!(m.attachments.len(), 1);
    assert_eq!(m.attachments[0].part_id, "2");
    assert_eq!(m.attachments[0].filename.as_deref(), Some("c.pdf"));
    assert!(!m.summary.seen);
    assert!(!e.imap.lock().unwrap().folder("INBOX").msgs[2].flags.contains("\\Seen"));

    let opts = ReadMailOptions { mark_seen: true, ..Default::default() };
    let m = e.backend.read(&e.account, PASSWORD, "INBOX", 1, &opts).await.unwrap();
    assert!(m.summary.seen);
    assert!(e.imap.lock().unwrap().folder("INBOX").msgs[0].flags.contains("\\Seen"));

    let err = e.backend.read(&e.account, PASSWORD, "INBOX", 99, &ReadMailOptions::default()).await.unwrap_err();
    assert!(matches!(err, BackendError::NotFound(_)), "{err:?}");
}

#[tokio::test]
async fn attachment_content_respects_the_cap() {
    let e = env().await;
    let a = e.backend.read_attachment(&e.account, PASSWORD, "INBOX", 3, "2", 1024).await.unwrap();
    assert_eq!(a.data, b"%PDF-1.4\n");
    assert_eq!(a.info.content_type, "application/pdf");
    let err = e.backend.read_attachment(&e.account, PASSWORD, "INBOX", 3, "2", 4).await.unwrap_err();
    assert!(matches!(err, BackendError::TooLarge(_)), "{err:?}");
    let err = e.backend.read_attachment(&e.account, PASSWORD, "INBOX", 3, "9", 1024).await.unwrap_err();
    assert!(matches!(err, BackendError::NotFound(_)), "{err:?}");
}

#[tokio::test]
async fn prepare_reply_all_and_forward() {
    let e = env().await;
    let req = ReplyRequest {
        folder: "INBOX".into(),
        uid: 2,
        mode: ReplyMode::ReplyAll,
        body_text: "Va bene.".into(),
        body_html: None,
        to: vec![],
        cc: vec![],
        bcc: vec![],
        quote_original: true,
        include_attachments: false,
    };
    let m = e.backend.prepare_reply(&e.account, PASSWORD, &req).await.unwrap();
    assert_eq!(m.subject, "Re: Riunione");
    assert_eq!(m.from.email, "me@example.com");
    assert_eq!(m.to.iter().map(|a| a.email.as_str()).collect::<Vec<_>>(), vec!["bob@example.org", "dave@example.org"]);
    assert_eq!(m.cc.iter().map(|a| a.email.as_str()).collect::<Vec<_>>(), vec!["carol@example.org"]);
    assert_eq!(m.in_reply_to.as_deref(), Some("<m2@example.org>"));
    assert_eq!(m.references, vec!["<m2@example.org>".to_string()]);
    assert!(m.body_text.starts_with("Va bene."));
    assert!(m.body_text.contains("> Domani alle 10?"));
    assert!(!m.body_text.contains("Example Inc."), "the signature is added by the engine, not here");

    let fwd = ReplyRequest {
        mode: ReplyMode::Forward,
        uid: 3,
        to: vec![addr("zed@example.net")],
        include_attachments: true,
        ..req.clone()
    };
    let m = e.backend.prepare_reply(&e.account, PASSWORD, &fwd).await.unwrap();
    assert_eq!(m.subject, "Fwd: Contratto");
    assert_eq!(m.attachments.len(), 1);
    assert_eq!(m.attachments[0].data, b"%PDF-1.4\n");
    assert!(m.in_reply_to.is_none());
}

fn outgoing() -> OutgoingMail {
    OutgoingMail {
        from: MailAddress { name: Some("Me Myself".into()), email: "me@example.com".into() },
        to: vec![addr("alice@example.org")],
        cc: vec![],
        bcc: vec![addr("hidden@example.org")],
        reply_to: vec![],
        subject: "Prova invio".into(),
        body_text: "Testo del messaggio".into(),
        body_html: None,
        in_reply_to: None,
        references: vec![],
        attachments: vec![],
    }
}

#[tokio::test]
async fn send_delivers_over_smtp_and_copies_to_sent() {
    let e = env().await;
    let r = e.backend.send(&e.account, PASSWORD, &outgoing()).await.unwrap();
    assert_eq!(r.accepted, vec!["alice@example.org", "hidden@example.org"]);
    assert_eq!(r.saved_to.as_deref(), Some("Sent"));

    let sent = e.smtp.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].rcpt.contains(&"hidden@example.org".to_string()));
    assert!(sent[0].data.contains("Subject: Prova invio"), "{}", sent[0].data);
    assert!(sent[0].data.contains(&format!("Message-ID: {}", r.message_id)), "{}", sent[0].data);
    assert!(sent[0].data.contains("Testo del messaggio"));
    assert!(!sent[0].data.contains("Example Inc."), "the backend sends exactly the approved body (no signature)");
    assert!(!sent[0].data.contains("hidden@example.org"), "Bcc must not reach the wire");

    let st = e.imap.lock().unwrap();
    let copy = &st.folder("Sent").msgs;
    assert_eq!(copy.len(), 1);
    let text = String::from_utf8_lossy(&copy[0].raw);
    assert!(text.contains("Bcc: hidden@example.org"), "the stored copy keeps Bcc: {text}");
    assert!(copy[0].flags.contains("\\Seen"));
}

#[tokio::test]
async fn send_refuses_bad_input_before_any_network_use() {
    let e = env().await;
    let mut m = outgoing();
    m.subject = "x\r\nBcc: evil@example.org".into();
    assert!(matches!(e.backend.send(&e.account, PASSWORD, &m).await, Err(BackendError::InvalidInput(_))));
    let mut m = outgoing();
    m.from.email = "boss@example.com".into();
    assert!(matches!(e.backend.send(&e.account, PASSWORD, &m).await, Err(BackendError::InvalidInput(_))));
    let mut acc = e.account.clone();
    acc.can_send = false;
    assert!(matches!(e.backend.send(&acc, PASSWORD, &outgoing()).await, Err(BackendError::ReadOnly(_))));
    assert!(e.smtp.lock().unwrap().is_empty());
}

#[tokio::test]
async fn smtp_auth_failure_is_reported() {
    let e = env().await;
    // IMAP is not involved in sending: a wrong password must fail at SMTP authentication
    let err = e.backend.send(&e.account, "wrong", &outgoing()).await.unwrap_err();
    assert!(matches!(err, BackendError::AuthFailed(_)), "{err:?}");
    assert!(e.smtp.lock().unwrap().is_empty());
}

#[tokio::test]
async fn save_draft_appends_with_draft_flag() {
    let e = env().await;
    let mut m = outgoing();
    m.to.clear();
    m.bcc.clear();
    let r = e.backend.save_draft(&e.account, PASSWORD, &m).await.unwrap();
    assert_eq!(r.folder, "Drafts");
    assert_eq!(r.uid, Some(1));
    let st = e.imap.lock().unwrap();
    let d = &st.folder("Drafts").msgs[0];
    assert!(d.flags.contains("\\Draft"));
    assert!(String::from_utf8_lossy(&d.raw).contains(&format!("Message-ID: {}", r.message_id)));
    assert!(e.smtp.lock().unwrap().is_empty(), "a draft is never sent");
}

#[tokio::test]
async fn move_flags_and_delete() {
    let e = env().await;
    // move with the MOVE extension
    let r = e.backend.move_messages(&e.account, PASSWORD, "INBOX", &[1, 99], "Archive").await.unwrap();
    assert_eq!((r.moved, r.destination.as_str()), (1, "Archive"));
    {
        let st = e.imap.lock().unwrap();
        assert_eq!(st.folder("INBOX").msgs.len(), 2);
        assert_eq!(st.folder("Archive").msgs.len(), 1);
    }
    let err = e.backend.move_messages(&e.account, PASSWORD, "INBOX", &[2], "Nowhere").await.unwrap_err();
    assert!(matches!(err, BackendError::NotFound(_)), "{err:?}");
    let err = e.backend.move_messages(&e.account, PASSWORD, "INBOX", &[2], "INBOX").await.unwrap_err();
    assert!(matches!(err, BackendError::InvalidInput(_)), "{err:?}");

    // flags
    let change = FlagChange { seen: Some(true), flagged: Some(true) };
    e.backend.set_flags(&e.account, PASSWORD, "INBOX", &[3], &change).await.unwrap();
    {
        let st = e.imap.lock().unwrap();
        let m = st.folder("INBOX").msgs.iter().find(|m| m.uid == 3).unwrap();
        assert!(m.flags.contains("\\Seen") && m.flags.contains("\\Flagged"));
    }
    let change = FlagChange { seen: Some(false), flagged: None };
    e.backend.set_flags(&e.account, PASSWORD, "INBOX", &[3], &change).await.unwrap();
    assert!(!e.imap.lock().unwrap().folder("INBOX").msgs.iter().find(|m| m.uid == 3).unwrap().flags.contains("\\Seen"));
    let err = e.backend.set_flags(&e.account, PASSWORD, "INBOX", &[3], &FlagChange::default()).await.unwrap_err();
    assert!(matches!(err, BackendError::InvalidInput(_)));

    // delete moves to Trash, a second delete from Trash removes for good
    let r = e.backend.delete_messages(&e.account, PASSWORD, "INBOX", &[2]).await.unwrap();
    assert_eq!((r.deleted, r.trash_folder.as_str()), (1, "Trash"));
    let trash_uid = {
        let st = e.imap.lock().unwrap();
        assert_eq!(st.folder("Trash").msgs.len(), 1);
        st.folder("Trash").msgs[0].uid
    };
    e.backend.delete_messages(&e.account, PASSWORD, "Trash", &[trash_uid]).await.unwrap();
    assert!(e.imap.lock().unwrap().folder("Trash").msgs.is_empty());
}

#[tokio::test]
async fn fetch_summaries_keeps_requested_order() {
    let e = env().await;
    let s = e.backend.fetch_summaries(&e.account, PASSWORD, "INBOX", &[2, 1, 77]).await.unwrap();
    assert_eq!(s.iter().map(|m| m.uid).collect::<Vec<_>>(), vec![2, 1]);
}

#[tokio::test]
async fn delete_target_matches_what_delete_does() {
    let e = env().await;
    let t = e.backend.delete_target(&e.account, PASSWORD, "INBOX").await.unwrap();
    assert_eq!((t.folder.as_str(), t.trash_folder.as_str(), t.permanent), ("INBOX", "Trash", false));
    // aliases and case differences resolve to the real Trash: that deletion is permanent
    for name in ["trash", "Bin", "TRASH"] {
        let t = e.backend.delete_target(&e.account, PASSWORD, name).await.unwrap();
        assert_eq!((t.folder.as_str(), t.permanent), ("Trash", true), "{name}");
    }
    let err = e.backend.delete_target(&e.account, PASSWORD, "Nowhere").await.unwrap_err();
    assert!(matches!(err, BackendError::NotFound(_)), "{err:?}");

    // a delete "from trash" (lower case) really expunges instead of moving Trash into itself
    e.backend.delete_messages(&e.account, PASSWORD, "INBOX", &[2]).await.unwrap();
    let trash_uid = e.imap.lock().unwrap().folder("Trash").msgs[0].uid;
    let r = e.backend.delete_messages(&e.account, PASSWORD, "trash", &[trash_uid]).await.unwrap();
    assert_eq!((r.deleted, r.trash_folder.as_str()), (1, "Trash"));
    assert!(e.imap.lock().unwrap().folder("Trash").msgs.is_empty());
}
