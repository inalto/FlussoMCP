//! The bridge must never route its (loopback) traffic through a proxy taken from the
//! environment: the connection would break and the bearer key would reach the proxy.
//! Separate test binary because it changes process environment variables.

use std::sync::Arc;

use flusso_bridge::{Bridge, Config};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[tokio::test]
async fn ignores_proxy_environment_variables() {
    // A proxy address where nothing listens: using it would fail the request.
    let dead = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let dead_addr = dead.local_addr().expect("addr");
    drop(dead);
    let proxy = format!("http://{dead_addr}");
    // SAFETY: this test binary has a single test, so no other thread reads the environment
    // concurrently while it is modified.
    unsafe {
        for name in ["HTTP_PROXY", "http_proxy", "HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"] {
            std::env::set_var(name, &proxy);
        }
        std::env::remove_var("NO_PROXY");
        std::env::remove_var("no_proxy");
    }

    let server = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = server.local_addr().expect("addr");
    tokio::spawn(async move {
        let Ok((mut stream, _)) = server.accept().await else { return };
        let mut buf = vec![0u8; 4096];
        let _ = stream.read(&mut buf).await;
        let body = r#"{"jsonrpc":"2.0","id":1,"result":{}}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(response.as_bytes()).await;
        let _ = stream.shutdown().await;
    });

    let bridge = Arc::new(
        Bridge::new(Config { url: format!("http://{addr}/mcp"), key: Some("flusso_k".into()) }).expect("client"),
    );
    let out = bridge.handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#).await.expect("answer");
    let value: Value = serde_json::from_str(&out).expect("json");
    assert_eq!(value["result"], serde_json::json!({}), "{out}");
}
