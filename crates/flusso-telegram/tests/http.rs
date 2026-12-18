//! `HttpTelegram` against a local fake server (wiremock): request shapes, error mapping and
//! the rule that the bot token (part of the URL) never appears in an error. The real Bot API
//! is never called.

use std::time::Duration;

use flusso_core::models::TelegramChatKind;
use flusso_core::telegram::{TelegramApi, TgButton, TgCommand, TgEdit, TgError, TgOutgoing, TgUpdateKind};
use flusso_telegram::{HttpTelegram, Pacing};
use serde_json::{Value, json};
use wiremock::matchers::{body_partial_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// Shaped like a real token; it only ever reaches 127.0.0.1.
const TOKEN: &str = "123456789:TEST-fake-token-not-real-aaaaaaaaaaa";

fn no_pacing() -> Pacing {
    Pacing { per_chat: Duration::ZERO, group_per_minute: 0, global_per_second: 0 }
}

fn client(server: &MockServer) -> HttpTelegram {
    HttpTelegram::with_base_url(server.uri()).with_pacing(no_pacing())
}

fn route(api_method: &str) -> String {
    format!("/bot{TOKEN}/{api_method}")
}

async fn answer(server: &MockServer, api_method: &str, status: u16, body: Value) {
    Mock::given(method("POST"))
        .and(path(route(api_method)))
        .respond_with(ResponseTemplate::new(status).set_body_json(body))
        .mount(server)
        .await;
}

fn assert_no_token(e: &TgError) {
    let shown = format!("{e} {e:?}");
    assert!(!shown.contains(TOKEN) && !shown.contains("fake-token"), "leak: {shown}");
}

#[tokio::test(flavor = "multi_thread")]
async fn requests_have_the_documented_shape() {
    let server = MockServer::start().await;
    let api = client(&server);

    answer(
        &server,
        "getMe",
        200,
        json!({"ok": true, "result": {
            "id": 42, "is_bot": true, "first_name": "Flusso", "username": "flusso_bot",
            "can_read_all_group_messages": false, "something_new": {"a": 1}
        }}),
    )
    .await;
    let me = api.get_me(TOKEN).await.unwrap();
    assert_eq!((me.id, me.username.as_str(), me.name.as_str()), (42, "flusso_bot", "Flusso"));
    assert_eq!(me.can_read_group_messages, Some(false));

    answer(&server, "getWebhookInfo", 200, json!({"ok": true, "result": {"url": "", "pending_update_count": 0}})).await;
    assert!(api.get_webhook_info(TOKEN).await.unwrap().url.is_empty());

    Mock::given(method("POST"))
        .and(path(route("getUpdates")))
        .and(body_partial_json(json!({
            "offset": 11, "timeout": 0, "limit": 100,
            "allowed_updates": ["message", "channel_post", "callback_query", "my_chat_member"]
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": true, "result": [
            {"update_id": 11, "message": {"message_id": 5, "date": 1_700_000_000,
                "chat": {"id": 7, "type": "private", "first_name": "Anna"},
                "from": {"id": 7, "is_bot": false, "first_name": "Anna"}, "text": "/start ABCD2345"}},
            {"update_id": 12, "callback_query": {"id": "q1", "from": {"id": 7, "first_name": "Anna"},
                "message": {"message_id": 9, "date": 0, "chat": {"id": 7, "type": "private"}},
                "chat_instance": "x", "data": "a:AAAAAAAAAAAAAAAAAAAAAA"}},
            {"update_id": 13, "poll": {"id": "p"}}
        ]})))
        .mount(&server)
        .await;
    let updates = api.get_updates(TOKEN, Some(11), 0).await.unwrap();
    assert_eq!(updates.iter().map(|u| u.update_id).collect::<Vec<_>>(), [11, 12, 13]);
    let TgUpdateKind::Message(m) = &updates[0].kind else { panic!("message expected") };
    assert_eq!((m.chat.kind, m.text.as_deref()), (TelegramChatKind::Private, Some("/start ABCD2345")));
    let TgUpdateKind::Callback(cb) = &updates[1].kind else { panic!("callback expected") };
    assert_eq!((cb.id.as_str(), cb.message.as_ref().unwrap().message_id), ("q1", 9));
    assert_eq!(updates[2].kind, TgUpdateKind::Other);

    // plain text as the AI sends it: no parse mode, no buttons, previews off
    Mock::given(method("POST"))
        .and(path(route("sendMessage")))
        .and(body_partial_json(json!({
            "chat_id": -5, "text": "ciao <b>", "link_preview_options": {"is_disabled": true},
            "protect_content": false, "disable_notification": true,
            "reply_parameters": {"message_id": 3}
        })))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"ok": true, "result": {"message_id": 77, "date": 1_700_000_100}})),
        )
        .mount(&server)
        .await;
    let plain =
        TgOutgoing { chat_id: -5, text: "ciao <b>".into(), silent: true, reply_to: Some(3), ..Default::default() };
    let sent = api.send_message(TOKEN, &plain).await.unwrap();
    assert_eq!((sent.message_id, sent.date.timestamp()), (77, 1_700_000_100));
    let request: Value = server.received_requests().await.unwrap().last().unwrap().body_json().unwrap();
    assert!(request.get("parse_mode").is_none() && request.get("reply_markup").is_none(), "{request}");

    // an approval card: HTML, protected, with its buttons
    Mock::given(method("POST"))
        .and(path(route("sendMessage")))
        .and(body_partial_json(json!({
            "chat_id": 7, "parse_mode": "HTML", "protect_content": true,
            "reply_markup": {"inline_keyboard": [[{"text": "Approva", "callback_data": "a:AAAAAAAAAAAAAAAAAAAAAA"}]]}
        })))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"ok": true, "result": {"message_id": 78, "date": 1}})),
        )
        .mount(&server)
        .await;
    let card = TgOutgoing {
        chat_id: 7,
        text: "<b>x</b>".into(),
        html: true,
        protect: true,
        keyboard: Some(vec![vec![TgButton { text: "Approva".into(), data: "a:AAAAAAAAAAAAAAAAAAAAAA".into() }]]),
        ..Default::default()
    };
    assert_eq!(api.send_message(TOKEN, &card).await.unwrap().message_id, 78);

    // editing without a keyboard removes the buttons
    Mock::given(method("POST"))
        .and(path(route("editMessageText")))
        .and(body_partial_json(json!({"chat_id": 7, "message_id": 78, "reply_markup": {"inline_keyboard": []}})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": true, "result": {"message_id": 78}})))
        .mount(&server)
        .await;
    let edit = TgEdit { chat_id: 7, message_id: 78, text: "fatto".into(), html: true, keyboard: None };
    api.edit_message(TOKEN, &edit).await.unwrap();

    Mock::given(method("POST"))
        .and(path(route("answerCallbackQuery")))
        .and(body_partial_json(json!({"callback_query_id": "q1", "text": "Eseguita", "show_alert": false})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": true, "result": true})))
        .mount(&server)
        .await;
    api.answer_callback(TOKEN, "q1", "Eseguita", false).await.unwrap();

    Mock::given(method("POST"))
        .and(path(route("setMyCommands")))
        .and(body_partial_json(json!({
            "commands": [{"command": "pending", "description": "Azioni in attesa"}],
            "scope": {"type": "all_private_chats"}
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": true, "result": true})))
        .mount(&server)
        .await;
    let commands = [TgCommand { command: "pending".into(), description: "Azioni in attesa".into() }];
    api.set_commands(TOKEN, &commands).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn errors_are_mapped_and_never_carry_the_token() {
    let server = MockServer::start().await;
    let api = client(&server);
    let fail = |code: u16, description: &str| json!({"ok": false, "error_code": code, "description": description});

    answer(&server, "getMe", 401, fail(401, "Unauthorized")).await;
    let e = api.get_me(TOKEN).await.unwrap_err();
    assert_eq!(e, TgError::Unauthorized);
    assert_no_token(&e);

    answer(&server, "getUpdates", 409, fail(409, "Conflict: terminated by other getUpdates request")).await;
    let e = api.get_updates(TOKEN, None, 0).await.unwrap_err();
    assert!(matches!(&e, TgError::Conflict(m) if m.contains("terminated by other")), "{e:?}");
    assert_no_token(&e);

    // a long wait is handed back to the caller, not slept through
    let slow =
        json!({"ok": false, "error_code": 429, "description": "Too Many Requests", "parameters": {"retry_after": 77}});
    answer(&server, "sendMessage", 429, slow).await;
    let msg = TgOutgoing { chat_id: 1, text: "x".into(), ..Default::default() };
    assert_eq!(api.send_message(TOKEN, &msg).await.unwrap_err(), TgError::RetryAfter(77));

    answer(&server, "editMessageText", 400, fail(400, "Bad Request: message is not modified")).await;
    let edit = TgEdit { chat_id: 1, message_id: 2, text: "x".into(), html: false, keyboard: None };
    assert!(
        matches!(api.edit_message(TOKEN, &edit).await.unwrap_err(), TgError::BadRequest(m) if m.contains("not modified"))
    );

    answer(&server, "answerCallbackQuery", 403, fail(403, "Forbidden: bot was blocked by the user")).await;
    assert!(matches!(api.answer_callback(TOKEN, "q", "", false).await.unwrap_err(), TgError::Forbidden(_)));

    answer(&server, "getWebhookInfo", 502, fail(502, "Bad Gateway")).await;
    assert_eq!(api.get_webhook_info(TOKEN).await.unwrap_err(), TgError::Server(502));

    // a server that is not Telegram at all (proxy error page, redirect): no JSON
    Mock::given(method("POST"))
        .and(path(route("setMyCommands")))
        .respond_with(ResponseTemplate::new(503).set_body_string("<html>down</html>"))
        .mount(&server)
        .await;
    assert_eq!(api.set_commands(TOKEN, &[]).await.unwrap_err(), TgError::Server(503));

    // a malformed token is answered with 404; a token of the wrong shape never matches a route
    let e = api.get_me("999:wrong").await.unwrap_err();
    assert_eq!(e, TgError::Unauthorized);
}

#[tokio::test(flavor = "multi_thread")]
async fn hostile_answers_and_dead_servers_do_not_leak_the_token() {
    // an answer that echoes the request URL: scrubbed before it becomes an error
    let server = MockServer::start().await;
    let api = client(&server);
    let echo = format!("Bad Request: cannot handle https://api.telegram.org/bot{TOKEN}/sendMessage");
    answer(&server, "sendMessage", 400, json!({"ok": false, "error_code": 400, "description": echo})).await;
    let msg = TgOutgoing { chat_id: 1, text: "x".into(), ..Default::default() };
    let e = api.send_message(TOKEN, &msg).await.unwrap_err();
    assert!(matches!(e, TgError::BadRequest(_)));
    assert_no_token(&e);

    // redirects are not followed (the token would travel to another host)
    let target = format!("{}/elsewhere", server.uri());
    Mock::given(method("POST"))
        .and(path(route("getMe")))
        .respond_with(ResponseTemplate::new(302).insert_header("location", target.as_str()))
        .mount(&server)
        .await;
    let e = api.get_me(TOKEN).await.unwrap_err();
    assert!(matches!(e, TgError::Protocol(_)), "{e:?}");
    assert_no_token(&e);
    assert!(server.received_requests().await.unwrap().iter().all(|r| r.url.path() != "/elsewhere"));

    // nothing listens there: a network error whose text has no URL
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let dead = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let api = HttpTelegram::with_base_url(dead).with_pacing(no_pacing());
    for e in [
        api.get_me(TOKEN).await.unwrap_err(),
        api.get_updates(TOKEN, Some(1), 0).await.unwrap_err(),
        api.send_message(TOKEN, &msg).await.unwrap_err(),
    ] {
        assert!(matches!(e, TgError::Network(_) | TgError::Timeout), "{e:?}");
        assert!(e.is_transient());
        assert_no_token(&e);
    }
    assert!(!format!("{api:?}").contains(TOKEN));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_short_rate_limit_is_waited_and_retried_once() {
    let server = MockServer::start().await;
    let api = client(&server);
    let limited =
        json!({"ok": false, "error_code": 429, "description": "Too Many Requests", "parameters": {"retry_after": 1}});
    Mock::given(method("POST"))
        .and(path(route("sendMessage")))
        .respond_with(ResponseTemplate::new(429).set_body_json(limited))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    answer(&server, "sendMessage", 200, json!({"ok": true, "result": {"message_id": 5, "date": 1}})).await;
    let started = std::time::Instant::now();
    let msg = TgOutgoing { chat_id: 1, text: "x".into(), ..Default::default() };
    assert_eq!(api.send_message(TOKEN, &msg).await.unwrap().message_id, 5);
    assert!(started.elapsed() >= Duration::from_millis(950), "{:?}", started.elapsed());
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn messages_to_one_chat_are_spaced() {
    let server = MockServer::start().await;
    let pacing = Pacing { per_chat: Duration::from_millis(300), group_per_minute: 0, global_per_second: 0 };
    let api = HttpTelegram::with_base_url(server.uri()).with_pacing(pacing);
    answer(&server, "sendMessage", 200, json!({"ok": true, "result": {"message_id": 5, "date": 1}})).await;
    let to = |chat_id| TgOutgoing { chat_id, text: "x".into(), ..Default::default() };
    let started = std::time::Instant::now();
    api.send_message(TOKEN, &to(1)).await.unwrap();
    api.send_message(TOKEN, &to(2)).await.unwrap();
    assert!(started.elapsed() < Duration::from_millis(250), "different chats do not wait: {:?}", started.elapsed());
    api.send_message(TOKEN, &to(1)).await.unwrap();
    assert!(started.elapsed() >= Duration::from_millis(290), "{:?}", started.elapsed());
}
