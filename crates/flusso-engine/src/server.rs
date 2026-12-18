//! MCP Streamable HTTP server (DESIGN section 6): JSON-RPC 2.0 over `POST /mcp` with
//! `application/json` responses, bearer auth per API key, Origin check, `?tags=` filter.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::Duration;

use axum::Router;
use axum::extract::{DefaultBodyLimit, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use flusso_core::{CoreError, Result};
use serde_json::{Value, json};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::access::CallContext;
use crate::engine::{CallError, Engine};
use crate::guidelines;

/// Protocol versions accepted, newest first.
pub const SUPPORTED_PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
/// Largest accepted request body (a `files_write` of 10 MiB in base64 fits).
pub const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;
/// Results whose text is longer than this are sent without the duplicate `structuredContent`.
pub const STRUCTURED_MAX_TEXT_BYTES: usize = 32 * 1024;
/// How long a stop waits for in-flight requests before aborting them.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(3);

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const INTERNAL_ERROR: i64 = -32603;

/// A running server. Dropping it without [`ServerHandle::shutdown`] leaves the task running
/// until the runtime ends.
#[derive(Debug)]
pub struct ServerHandle {
    addr: SocketAddr,
    shutdown: Option<oneshot::Sender<()>>,
    join: JoinHandle<()>,
}

impl ServerHandle {
    /// The address actually bound (useful with port 0).
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Graceful shutdown: stops accepting, lets in-flight requests finish for a short grace
    /// period, then aborts the rest (queued actions are persisted and unaffected).
    pub async fn shutdown(mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if tokio::time::timeout(SHUTDOWN_GRACE, &mut self.join).await.is_err() {
            self.join.abort();
            let _ = (&mut self.join).await;
        }
    }
}

/// Binds `addr` and serves the MCP endpoint for `engine`.
pub async fn serve(engine: Engine, addr: SocketAddr) -> Result<ServerHandle> {
    let listener = tokio::net::TcpListener::bind(addr).await.map_err(|e| match e.kind() {
        std::io::ErrorKind::AddrInUse => CoreError::Conflict(format!(
            "port {} is already in use by another program: choose a different port in Settings",
            addr.port()
        )),
        std::io::ErrorKind::PermissionDenied => {
            CoreError::Conflict(format!("not allowed to listen on {addr}: choose a port above 1024"))
        }
        _ => CoreError::Io(e),
    })?;
    let local = listener.local_addr()?;
    let app = router(engine);
    let (tx, rx) = oneshot::channel::<()>();
    let join = tokio::spawn(async move {
        let server = axum::serve(listener, app).with_graceful_shutdown(async {
            let _ = rx.await;
        });
        if let Err(e) = server.await {
            tracing::error!(error = %e, "MCP server stopped with an error");
        }
    });
    Ok(ServerHandle { addr: local, shutdown: Some(tx), join })
}

/// The axum router (exposed for embedding).
pub fn router(engine: Engine) -> Router {
    Router::new()
        .route("/mcp", get(method_not_allowed).post(post_mcp).delete(method_not_allowed))
        .route("/health", get(health))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .with_state(engine)
}

async fn method_not_allowed() -> Response {
    let mut r =
        (StatusCode::METHOD_NOT_ALLOWED, axum::Json(json!({"error": "use POST for MCP requests"}))).into_response();
    r.headers_mut().insert(header::ALLOW, HeaderValue::from_static("POST"));
    r
}

async fn health(State(engine): State<Engine>) -> Response {
    let paused = engine.store().get_settings().map(|s| s.server.paused).unwrap_or(false);
    axum::Json(json!({"status": "ok", "version": crate::VERSION, "paused": paused})).into_response()
}

/// `true` for a missing Origin or one pointing at this machine (DNS-rebinding defence).
pub fn origin_allowed(origin: &str) -> bool {
    let Some((_, rest)) = origin.trim().split_once("://") else { return false };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let authority = authority.rsplit_once('@').map(|(_, h)| h).unwrap_or(authority);
    let host = if let Some(stripped) = authority.strip_prefix('[') {
        match stripped.split_once(']') {
            Some((h, _)) => h.to_owned(),
            None => return false,
        }
    } else {
        authority.split(':').next().unwrap_or_default().to_owned()
    };
    let host = host.to_ascii_lowercase();
    host == "localhost"
        || host.ends_with(".localhost")
        || host == "::1"
        || host.parse::<std::net::Ipv4Addr>().is_ok_and(|ip| ip.is_loopback())
}

fn rpc_result(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn rpc_error(id: &Value, code: i64, message: impl Into<String>) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message.into()}})
}

fn json_response(status: StatusCode, body: &Value) -> Response {
    (status, axum::Json(body.clone())).into_response()
}

fn bearer(headers: &HeaderMap) -> Option<String> {
    let v = headers.get(header::AUTHORIZATION)?.to_str().ok()?.trim();
    let (scheme, token) = v.split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then(|| token.trim().to_owned())
}

/// `WWW-Authenticate` of a 401: no `error` when the request carried no credentials (RFC 6750
/// section 3.1), `invalid_token` with a description otherwise.
fn www_authenticate(had_token: bool, failure: flusso_core::AuthFailure) -> HeaderValue {
    if had_token {
        HeaderValue::from_str(&format!(
            "Bearer realm=\"FlussoMCP\", error=\"invalid_token\", error_description=\"{failure}\""
        ))
        .unwrap_or_else(|_| HeaderValue::from_static("Bearer realm=\"FlussoMCP\", error=\"invalid_token\""))
    } else {
        HeaderValue::from_static("Bearer realm=\"FlussoMCP\"")
    }
}

async fn post_mcp(
    State(engine): State<Engine>,
    Query(query): Query<HashMap<String, String>>,
    request: Request,
) -> Response {
    let (parts, body) = request.into_parts();
    let headers = &parts.headers;
    // Origin and key are checked before the body is read: an unauthenticated client cannot
    // make the server buffer (up to MAX_BODY_BYTES) request bodies.
    if let Some(origin) = headers.get(header::ORIGIN) {
        let ok = origin.to_str().is_ok_and(origin_allowed);
        if !ok {
            return json_response(StatusCode::FORBIDDEN, &json!({"error": "forbidden origin"}));
        }
    }

    let token = bearer(headers);
    let key = match engine.authenticate(token.as_deref()) {
        Ok(k) => k,
        Err(failure) => {
            let mut r = json_response(
                StatusCode::UNAUTHORIZED,
                &rpc_error(&Value::Null, -32001, format!("unauthorized: {failure}")),
            );
            let had_token = token.as_deref().is_some_and(|t| !t.trim().is_empty());
            r.headers_mut().insert(header::WWW_AUTHENTICATE, www_authenticate(had_token, failure));
            return r;
        }
    };

    if let Some(v) = headers.get("mcp-protocol-version") {
        let ok = v.to_str().is_ok_and(|s| SUPPORTED_PROTOCOL_VERSIONS.contains(&s.trim()));
        if !ok {
            return json_response(
                StatusCode::BAD_REQUEST,
                &rpc_error(&Value::Null, INVALID_REQUEST, "unsupported MCP-Protocol-Version"),
            );
        }
    }

    let body = match axum::body::to_bytes(body, MAX_BODY_BYTES).await {
        Ok(b) => b,
        Err(_) => {
            return json_response(
                StatusCode::PAYLOAD_TOO_LARGE,
                &rpc_error(&Value::Null, INVALID_REQUEST, "request body too large or unreadable"),
            );
        }
    };
    let message: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &rpc_error(&Value::Null, PARSE_ERROR, format!("parse error: {e}")),
            );
        }
    };

    let tag_filter = match query
        .get("tags")
        .map(|t| t.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect::<Vec<_>>())
    {
        Some(names) if !names.is_empty() => match engine.store().tag_ids_by_names(&names) {
            Ok(ids) => Some(ids),
            Err(e) => {
                return json_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &rpc_error(&Value::Null, INTERNAL_ERROR, e.to_string()),
                );
            }
        },
        _ => None,
    };
    let ctx = CallContext::with_tag_filter(key, tag_filter);

    match message {
        Value::Array(items) => {
            if items.is_empty() {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    &rpc_error(&Value::Null, INVALID_REQUEST, "empty batch"),
                );
            }
            let mut set = tokio::task::JoinSet::new();
            for (i, item) in items.into_iter().enumerate() {
                let engine = engine.clone();
                let ctx = ctx.clone();
                set.spawn(async move { (i, handle_message(&engine, &ctx, item).await) });
            }
            let mut out: Vec<(usize, Value)> = Vec::new();
            while let Some(joined) = set.join_next().await {
                match joined {
                    Ok((i, Some(v))) => out.push((i, v)),
                    Ok((_, None)) => {}
                    Err(e) => tracing::error!(error = %e, "batch item failed"),
                }
            }
            if out.is_empty() {
                return StatusCode::ACCEPTED.into_response();
            }
            out.sort_by_key(|(i, _)| *i);
            json_response(StatusCode::OK, &Value::Array(out.into_iter().map(|(_, v)| v).collect()))
        }
        single => match handle_message(&engine, &ctx, single).await {
            Some(v) => json_response(StatusCode::OK, &v),
            None => StatusCode::ACCEPTED.into_response(),
        },
    }
}

/// Handles one JSON-RPC message; `None` for notifications and client responses.
pub async fn handle_message(engine: &Engine, ctx: &CallContext, msg: Value) -> Option<Value> {
    let Value::Object(obj) = msg else {
        return Some(rpc_error(&Value::Null, INVALID_REQUEST, "invalid request: expected a JSON object"));
    };
    let id = obj.get("id").cloned();
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Some(rpc_error(
            &id.unwrap_or(Value::Null),
            INVALID_REQUEST,
            "invalid request: jsonrpc must be \"2.0\"",
        ));
    }
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        if obj.contains_key("result") || obj.contains_key("error") {
            return None; // a response from the client (we never send requests): ignore
        }
        return Some(rpc_error(&id.unwrap_or(Value::Null), INVALID_REQUEST, "invalid request: missing method"));
    };
    let params = obj.get("params").cloned().unwrap_or(Value::Null);
    let Some(id) = id else {
        // Notification (initialized, cancelled, ...): nothing to answer.
        return None;
    };
    if !(id.is_string() || id.is_number()) {
        return Some(rpc_error(&Value::Null, INVALID_REQUEST, "invalid request: id must be a string or a number"));
    }
    Some(match dispatch(engine, ctx, method, &params).await {
        Ok(result) => rpc_result(&id, result),
        Err((code, message)) => rpc_error(&id, code, message),
    })
}

type RpcResult = std::result::Result<Value, (i64, String)>;

fn internal(e: impl std::fmt::Display) -> (i64, String) {
    tracing::error!(error = %e, "internal error while handling an MCP request");
    (INTERNAL_ERROR, format!("internal error: {e}"))
}

async fn dispatch(engine: &Engine, ctx: &CallContext, method: &str, params: &Value) -> RpcResult {
    let store = engine.store();
    match method {
        "initialize" => {
            let requested = params.get("protocolVersion").and_then(Value::as_str).unwrap_or_default();
            let version = SUPPORTED_PROTOCOL_VERSIONS
                .iter()
                .find(|v| **v == requested)
                .copied()
                .unwrap_or(SUPPORTED_PROTOCOL_VERSIONS[0]);
            let tools = engine.visible_tools(ctx).map_err(internal)?;
            let gl = guidelines::applicable(store, ctx, &tools).map_err(internal)?;
            Ok(json!({
                "protocolVersion": version,
                "capabilities": {
                    "tools": {"listChanged": false},
                    "prompts": {"listChanged": false},
                    "resources": {"listChanged": false, "subscribe": false},
                    "logging": {},
                },
                "serverInfo": {"name": "flusso-mcp", "title": "FlussoMCP", "version": crate::VERSION},
                "instructions": guidelines::instructions(&gl),
            }))
        }
        "ping" => Ok(json!({})),
        "logging/setLevel" => Ok(json!({})),
        "resources/list" => Ok(json!({"resources": []})),
        "resources/templates/list" => Ok(json!({"resourceTemplates": []})),
        "tools/list" => {
            let tools = engine.visible_tools(ctx).map_err(internal)?;
            let gl = guidelines::applicable(store, ctx, &tools).map_err(internal)?;
            let list: Vec<Value> = tools
                .iter()
                .map(|t| {
                    json!({
                        "name": t.def.name,
                        "title": t.def.title,
                        "description": guidelines::tool_description(t, &gl),
                        "inputSchema": t.def.input_schema,
                        "annotations": t.def.annotations.to_json(t.def.title),
                    })
                })
                .collect();
            Ok(json!({"tools": list}))
        }
        "tools/call" => {
            let name =
                params.get("name").and_then(Value::as_str).ok_or((INVALID_PARAMS, "missing tool name".to_owned()))?;
            let args = params.get("arguments").cloned().unwrap_or(Value::Null);
            if !(args.is_object() || args.is_null()) {
                return Err((INVALID_PARAMS, "arguments must be an object".to_owned()));
            }
            match engine.call_tool(ctx, name, args).await {
                Ok(r) => {
                    // No tool declares an outputSchema, so structuredContent is optional: a large
                    // result (a file part, a long listing) is sent once, as text, not twice.
                    let mut out = json!({ "content": [{"type": "text", "text": r.text}], "isError": r.is_error });
                    if r.text.len() <= STRUCTURED_MAX_TEXT_BYTES {
                        out["structuredContent"] = r.structured;
                    }
                    Ok(out)
                }
                Err(CallError::UnknownTool(n)) => Err((INVALID_PARAMS, format!("Unknown tool: {n}"))),
                Err(CallError::Internal(e)) => Err(internal(e)),
            }
        }
        "prompts/list" => {
            let tools = engine.visible_tools(ctx).map_err(internal)?;
            let gl = guidelines::applicable(store, ctx, &tools).map_err(internal)?;
            let prompts: Vec<Value> = guidelines::prompts(&gl)
                .into_iter()
                .map(|p| json!({"name": p.name, "title": p.title, "description": p.description, "arguments": []}))
                .collect();
            Ok(json!({"prompts": prompts}))
        }
        "prompts/get" => {
            let name =
                params.get("name").and_then(Value::as_str).ok_or((INVALID_PARAMS, "missing prompt name".to_owned()))?;
            let tools = engine.visible_tools(ctx).map_err(internal)?;
            let gl = guidelines::applicable(store, ctx, &tools).map_err(internal)?;
            let p = guidelines::prompts(&gl)
                .into_iter()
                .find(|p| p.name == name || p.guideline_id == name)
                .ok_or((INVALID_PARAMS, format!("Unknown prompt: {name}")))?;
            Ok(json!({
                "description": p.description,
                "messages": [{
                    "role": "user",
                    "content": {"type": "text", "text": format!("# {}\n\n{}", p.title, p.body)},
                }],
            }))
        }
        other => Err((METHOD_NOT_FOUND, format!("Method not found: {other}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins() {
        for ok in [
            "http://localhost:3000",
            "http://127.0.0.1",
            "https://127.0.0.2:8443/x",
            "http://[::1]:7411",
            "tauri://localhost",
            "http://tauri.localhost",
            "http://LOCALHOST",
        ] {
            assert!(origin_allowed(ok), "{ok}");
        }
        for bad in [
            "null",
            "http://evil.com",
            "http://localhost.evil.com",
            "http://127.0.0.1.evil.com",
            "http://192.168.1.5:7411",
            "http://[::2]",
            "http://localhost@evil.com",
            "",
        ] {
            assert!(!origin_allowed(bad), "{bad}");
        }
    }
}
