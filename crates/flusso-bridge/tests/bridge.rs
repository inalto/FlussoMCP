//! End-to-end tests of the bridge against a tiny mock HTTP server (no FlussoMCP needed).

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use std::time::Duration;

use flusso_bridge::{Bridge, Config, ERR_AUTH, ERR_PARSE, ERR_TIMEOUT, ERR_UNREACHABLE, run};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

const KEY: &str = "flusso_test_key_0123456789";

/// What the mock saw in one request.
#[derive(Debug, Clone)]
struct Seen {
    authorization: Option<String>,
    body: String,
}

/// Answers `(status, body)` for each request; `None` body means an empty response.
type Responder = Arc<dyn Fn(&Seen) -> (u16, String) + Send + Sync>;

struct Mock {
    url: String,
    seen: Arc<Mutex<Vec<Seen>>>,
}

async fn spawn_mock(responder: Responder) -> Mock {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let addr: SocketAddr = listener.local_addr().expect("addr");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen_for_task = Arc::clone(&seen);
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else { return };
            let responder = Arc::clone(&responder);
            let seen = Arc::clone(&seen_for_task);
            tokio::spawn(async move { serve_one(stream, responder, seen).await });
        }
    });
    Mock { url: format!("http://{addr}/mcp"), seen }
}

async fn serve_one(mut stream: TcpStream, responder: Responder, seen: Arc<Mutex<Vec<Seen>>>) {
    let Some(request) = read_request(&mut stream).await else { return };
    let (status, body) = responder(&request);
    seen.lock().expect("lock").push(request);
    let reason = match status {
        200 => "OK",
        202 => "Accepted",
        401 => "Unauthorized",
        _ => "Error",
    };
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
}

/// Minimal HTTP/1.1 request reader: headers, then `Content-Length` bytes of body.
async fn read_request(stream: &mut TcpStream) -> Option<Seen> {
    let mut buf = Vec::new();
    let header_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        let mut chunk = [0u8; 1024];
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut content_length = 0usize;
    let mut authorization = None;
    for line in head.lines().skip(1) {
        if let Some((name, value)) = line.split_once(':') {
            let value = value.trim();
            match name.trim().to_ascii_lowercase().as_str() {
                "content-length" => content_length = value.parse().ok()?,
                "authorization" => authorization = Some(value.to_owned()),
                _ => {}
            }
        }
    }
    let mut body = buf[header_end + 4..].to_vec();
    while body.len() < content_length {
        let mut chunk = [0u8; 1024];
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(content_length);
    Some(Seen { authorization, body: String::from_utf8_lossy(&body).to_string() })
}

fn bridge_for(url: &str, key: Option<&str>) -> Arc<Bridge> {
    Arc::new(Bridge::new(Config { url: url.to_owned(), key: key.map(str::to_owned) }).expect("client"))
}

/// Responder that echoes the request id back as an empty result; notifications get 202 like the
/// real server does.
fn echo_responder() -> Responder {
    Arc::new(|seen: &Seen| {
        let request: Value = serde_json::from_str(&seen.body).expect("json request");
        if request.get("id").is_none() {
            return (202, String::new());
        }
        let answer = json!({"jsonrpc": "2.0", "id": request["id"], "result": {}});
        (200, answer.to_string())
    })
}

/// A local port that nothing listens on (bound then released).
async fn closed_url() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    drop(listener);
    format!("http://{addr}/mcp")
}

fn parse(line: &str) -> Value {
    serde_json::from_str(line).expect("valid json output")
}

#[tokio::test]
async fn forwards_with_bearer_key_and_returns_one_compact_line() {
    let pretty: Responder = Arc::new(|seen: &Seen| {
        let request: Value = serde_json::from_str(&seen.body).expect("json");
        let answer = serde_json::to_string_pretty(&json!({"jsonrpc":"2.0","id":request["id"],"result":{"tools":[]}}))
            .expect("pretty");
        (200, answer)
    });
    let mock = spawn_mock(pretty).await;
    let bridge = bridge_for(&mock.url, Some(KEY));
    let line = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;

    let out = bridge.handle_line(line).await.expect("answer");

    assert!(!out.contains('\n'), "answer must be a single line");
    assert_eq!(parse(&out)["id"], 1);
    let seen = mock.seen.lock().expect("lock");
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].authorization.as_deref(), Some(&*format!("Bearer {KEY}")));
    assert_eq!(seen[0].body, line);
}

#[tokio::test]
async fn notification_accepted_with_202_produces_no_output() {
    let mock = spawn_mock(Arc::new(|_: &Seen| (202, String::new()))).await;
    let bridge = bridge_for(&mock.url, Some(KEY));

    let out = bridge.handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).await;

    assert_eq!(out, None);
}

#[tokio::test]
async fn unauthorized_answers_the_request_with_an_actionable_error() {
    let mock = spawn_mock(Arc::new(|_: &Seen| (401, String::from("{}")))).await;
    let bridge = bridge_for(&mock.url, Some("flusso_wrong"));

    let out = bridge.handle_line(r#"{"jsonrpc":"2.0","id":"req-7","method":"ping"}"#).await.expect("answer");

    let value = parse(&out);
    assert_eq!(value["id"], "req-7");
    assert_eq!(value["error"]["code"], ERR_AUTH);
    let message = value["error"]["message"].as_str().expect("message");
    assert!(message.contains("chiave"), "message should point at the key: {message}");
    assert!(!out.contains("flusso_wrong"), "the key must never be echoed back");
}

#[tokio::test]
async fn unreachable_server_answers_requests_with_an_error() {
    let url = closed_url().await;
    let bridge = bridge_for(&url, Some(KEY));

    let out = bridge.handle_line(r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#).await.expect("answer");

    let value = parse(&out);
    assert_eq!(value["id"], 3);
    assert_eq!(value["error"]["code"], ERR_UNREACHABLE);
    assert!(value["error"]["message"].as_str().expect("message").contains("avvia"));
}

#[tokio::test]
async fn slow_server_timeout_is_not_reported_as_unreachable() {
    // Accepts the connection and reads the request, but never answers.
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        let mut held = Vec::new();
        loop {
            let Ok((stream, _)) = listener.accept().await else { return };
            held.push(stream);
        }
    });
    let config = Config { url: format!("http://{addr}/mcp"), key: Some(KEY.to_owned()) };
    let bridge = Bridge::with_request_timeout(config, Duration::from_millis(300)).expect("client");

    let out = bridge.handle_line(r#"{"jsonrpc":"2.0","id":4,"method":"tools/call"}"#).await.expect("answer");

    let value = parse(&out);
    assert_eq!(value["id"], 4);
    assert_eq!(value["error"]["code"], ERR_TIMEOUT);
    let message = value["error"]["message"].as_str().expect("message");
    assert!(message.contains("flusso_action_status"), "{message}");
    assert!(!message.contains("avvia"), "{message}");
}

#[tokio::test]
async fn unreachable_server_stays_silent_for_notifications() {
    let url = closed_url().await;
    let bridge = bridge_for(&url, Some(KEY));

    let out = bridge.handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).await;

    assert_eq!(out, None);
}

#[tokio::test]
async fn invalid_json_gets_a_parse_error_with_null_id() {
    let bridge = bridge_for("http://127.0.0.1:9/mcp", Some(KEY));

    let out = bridge.handle_line("{not json").await.expect("answer");

    let value = parse(&out);
    assert_eq!(value["id"], Value::Null);
    assert_eq!(value["error"]["code"], ERR_PARSE);
}

#[tokio::test]
async fn blank_lines_are_ignored() {
    let bridge = bridge_for("http://127.0.0.1:9/mcp", Some(KEY));
    assert_eq!(bridge.handle_line("   ").await, None);
}

#[tokio::test]
async fn batch_is_forwarded_and_answered_as_an_array() {
    let batch: Responder = Arc::new(|seen: &Seen| {
        let requests: Vec<Value> = serde_json::from_str(&seen.body).expect("array");
        let answers: Vec<Value> = requests
            .iter()
            .filter(|r| r.get("id").is_some())
            .map(|r| json!({"jsonrpc":"2.0","id":r["id"],"result":{}}))
            .collect();
        (200, Value::Array(answers).to_string())
    });
    let mock = spawn_mock(batch).await;
    let bridge = bridge_for(&mock.url, Some(KEY));
    let line = r#"[{"jsonrpc":"2.0","method":"notifications/initialized"},{"jsonrpc":"2.0","id":1,"method":"ping"},{"jsonrpc":"2.0","id":2,"method":"ping"}]"#;

    let out = bridge.handle_line(line).await.expect("answer");

    let value = parse(&out);
    assert_eq!(value.as_array().map(Vec::len), Some(2));
}

#[tokio::test]
async fn unreachable_batch_answers_each_request_and_nothing_else() {
    let url = closed_url().await;
    let bridge = bridge_for(&url, Some(KEY));
    let line = r#"[{"jsonrpc":"2.0","method":"notifications/initialized"},{"jsonrpc":"2.0","id":9,"method":"ping"}]"#;

    let out = bridge.handle_line(line).await.expect("answer");

    let value = parse(&out);
    let items = value.as_array().expect("array");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["id"], 9);
    assert_eq!(items[0]["error"]["code"], ERR_UNREACHABLE);
}

#[tokio::test]
async fn run_handles_concurrent_requests_with_one_line_each_and_exits_on_eof() {
    let mock = spawn_mock(echo_responder()).await;
    let bridge = bridge_for(&mock.url, Some(KEY));

    let (mut input_writer, input_reader) = tokio::io::duplex(64 * 1024);
    let (output_writer, output_reader) = tokio::io::duplex(64 * 1024);
    let task = tokio::spawn(run(bridge, input_reader, output_writer));

    let mut payload = String::new();
    for id in 0..25 {
        payload.push_str(&format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"ping\"}}\n"));
        if id % 5 == 0 {
            payload.push_str("{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n");
        }
    }
    input_writer.write_all(payload.as_bytes()).await.expect("write input");
    drop(input_writer); // EOF

    let mut lines = BufReader::new(output_reader).lines();
    let mut ids = Vec::new();
    while let Some(line) = lines.next_line().await.expect("read output") {
        let value = parse(&line);
        ids.push(value["id"].as_u64().expect("numeric id"));
    }
    task.await.expect("join").expect("run ok");

    ids.sort_unstable();
    assert_eq!(ids, (0..25).collect::<Vec<u64>>());
    // 25 requests plus 5 notifications were forwarded; only the requests produced output lines.
    assert_eq!(mock.seen.lock().expect("lock").len(), 30);
}

#[tokio::test]
async fn run_returns_after_eof_without_input() {
    let bridge = bridge_for("http://127.0.0.1:9/mcp", Some(KEY));
    let (input_writer, input_reader) = tokio::io::duplex(1024);
    let (output_writer, _output_reader) = tokio::io::duplex(1024);
    drop(input_writer);

    run(bridge, input_reader, output_writer).await.expect("clean exit");
}
