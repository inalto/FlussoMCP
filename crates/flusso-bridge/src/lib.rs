//! stdio <-> Streamable HTTP bridge for FlussoMCP (see docs/DESIGN.md section 6).
//!
//! The bridge reads newline-delimited JSON-RPC messages from an input stream, forwards each one
//! to the FlussoMCP HTTP endpoint with the bearer key, and writes the answer back as exactly one
//! line. Requests are handled concurrently; every response is written as a whole line by a single
//! writer task, so lines never interleave. Notifications (no `id`) get no output. Failures are
//! reported to the client as JSON-RPC errors, and diagnostics go to stderr only.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use reqwest::StatusCode;
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

/// Endpoint used when neither `--url` nor `FLUSSO_URL` is given.
pub const DEFAULT_URL: &str = "http://127.0.0.1:7411/mcp";

/// The server keeps a tool call open while it waits for an approval (at most 120 s), so the
/// total request timeout has to be longer than that.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(180);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// JSON-RPC error codes produced by the bridge itself.
pub const ERR_PARSE: i64 = -32700;
pub const ERR_INVALID_REQUEST: i64 = -32600;
pub const ERR_INTERNAL: i64 = -32603;
/// Server-defined range: FlussoMCP is not reachable.
pub const ERR_UNREACHABLE: i64 = -32000;
/// Server-defined range: the API key was rejected.
pub const ERR_AUTH: i64 = -32001;
/// Server-defined range: FlussoMCP was reached but did not answer in time (the call may still
/// have been carried out).
pub const ERR_TIMEOUT: i64 = -32002;

const AUTH_MESSAGE: &str = "FlussoMCP ha rifiutato la chiave API (401): controlla --key / FLUSSO_API_KEY \
     e che la chiave non sia revocata o scaduta.";

/// Where to forward messages and with which key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub url: String,
    /// Bearer key. Never printed or logged.
    pub key: Option<String>,
}

/// Why the command line could not be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArgError {
    /// `--help` was requested.
    Help,
    /// An argument the bridge does not know.
    Unknown(String),
    /// An option that needs a value was given without one.
    MissingValue(String),
}

impl std::fmt::Display for ArgError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ArgError::Help => f.write_str("richiesta di aiuto"),
            ArgError::Unknown(arg) => write!(f, "argomento sconosciuto: {arg}"),
            ArgError::MissingValue(opt) => write!(f, "manca il valore per {opt}"),
        }
    }
}

/// Usage text, printed for `--help`.
pub const USAGE: &str = "\
flusso-bridge: ponte stdio <-> HTTP per FlussoMCP

Uso:
  flusso-bridge [--url <URL>] [--key <CHIAVE>]

Opzioni (o variabili d'ambiente):
  --url <URL>    endpoint MCP di FlussoMCP   (FLUSSO_URL, default http://127.0.0.1:7411/mcp)
  --key <CHIAVE> chiave API flusso_...        (FLUSSO_API_KEY)
  -h, --help     mostra questo aiuto

Preferisci la variabile FLUSSO_API_KEY: gli argomenti sono visibili nella lista dei processi.
";

/// Reads the configuration: command-line options win over environment variables.
///
/// `env` looks up an environment variable; empty values count as unset.
pub fn parse_args<I, F>(args: I, env: F) -> Result<Config, ArgError>
where
    I: IntoIterator<Item = String>,
    F: Fn(&str) -> Option<String>,
{
    let mut url: Option<String> = None;
    let mut key: Option<String> = None;
    let mut args = args.into_iter();

    while let Some(arg) = args.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name.to_owned(), Some(value.to_owned())),
            _ => (arg.clone(), None),
        };
        match name.as_str() {
            "-h" | "--help" => return Err(ArgError::Help),
            "--url" | "--key" => {
                let value = match inline {
                    Some(value) => value,
                    None => args.next().ok_or_else(|| ArgError::MissingValue(name.clone()))?,
                };
                if name == "--url" {
                    url = Some(value);
                } else {
                    key = Some(value);
                }
            }
            _ => return Err(ArgError::Unknown(arg)),
        }
    }

    let url =
        url.or_else(|| env("FLUSSO_URL").filter(|v| !v.trim().is_empty())).unwrap_or_else(|| DEFAULT_URL.to_owned());
    let key = key.or_else(|| env("FLUSSO_API_KEY").filter(|v| !v.trim().is_empty())).map(|k| k.trim().to_owned());

    Ok(Config { url: url.trim().to_owned(), key })
}

/// A failed forward, already worded for the MCP client.
#[derive(Debug)]
struct Failure {
    code: i64,
    message: String,
}

impl Failure {
    fn new(code: i64, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
}

/// Forwards single messages to a FlussoMCP endpoint.
#[derive(Debug, Clone)]
pub struct Bridge {
    client: reqwest::Client,
    url: String,
    key: Option<String>,
}

impl Bridge {
    /// Builds the HTTP client (rustls, no OpenSSL).
    pub fn new(config: Config) -> Result<Self, reqwest::Error> {
        Self::with_request_timeout(config, REQUEST_TIMEOUT)
    }

    /// Like [`Bridge::new`] with a custom whole-request timeout (tests).
    ///
    /// Proxies are never used: the bridge talks to the FlussoMCP app on this machine (or on the
    /// LAN), and sending that traffic through `HTTP_PROXY` / a system proxy would both break the
    /// connection and hand the bearer key to a third party.
    pub fn with_request_timeout(config: Config, timeout: Duration) -> Result<Self, reqwest::Error> {
        let client = reqwest::Client::builder().no_proxy().connect_timeout(CONNECT_TIMEOUT).timeout(timeout).build()?;
        Ok(Self { client, url: config.url, key: config.key })
    }

    /// Endpoint this bridge forwards to.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Handles one input line and returns the single output line (without newline), if any.
    ///
    /// Notifications and accepted-without-body answers return `None`. Requests that cannot be
    /// answered get a JSON-RPC error with their own `id`.
    pub async fn handle_line(&self, line: &str) -> Option<String> {
        let line = line.trim();
        if line.is_empty() {
            return None;
        }
        let parsed: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(err) => {
                return Some(error_value(Value::Null, ERR_PARSE, &format!("JSON non valido: {err}")).to_string());
            }
        };
        if matches!(&parsed, Value::Array(items) if items.is_empty()) {
            return Some(error_value(Value::Null, ERR_INVALID_REQUEST, "batch vuoto").to_string());
        }

        match self.forward(line).await {
            Ok(Some(body)) => match serde_json::from_str::<Value>(&body) {
                Ok(value) => Some(value.to_string()),
                Err(_) => error_response(&parsed, ERR_INTERNAL, "risposta non valida da FlussoMCP"),
            },
            Ok(None) => error_response(&parsed, ERR_INTERNAL, "FlussoMCP non ha restituito una risposta"),
            Err(failure) => {
                eprintln!("flusso-bridge: {}", failure.message);
                error_response(&parsed, failure.code, &failure.message)
            }
        }
    }

    /// POSTs one message. `Ok(None)` means no body was returned (202 or an empty 2xx body).
    async fn forward(&self, body: &str) -> Result<Option<String>, Failure> {
        let mut request = self
            .client
            .post(&self.url)
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json, text/event-stream")
            .body(body.to_owned());
        if let Some(key) = &self.key {
            request = request.bearer_auth(key);
        }

        let response = request.send().await.map_err(|err| self.network_failure(&err))?;
        let status = response.status();
        if status == StatusCode::UNAUTHORIZED {
            return Err(Failure::new(ERR_AUTH, AUTH_MESSAGE));
        }
        if status == StatusCode::ACCEPTED {
            return Ok(None);
        }
        let text = response.text().await.map_err(|err| self.network_failure(&err))?;
        let trimmed = text.trim();
        // A non-2xx answer is useful only when it is a JSON-RPC error body.
        if !status.is_success() && serde_json::from_str::<Value>(trimmed).is_err() {
            return Err(Failure::new(ERR_INTERNAL, format!("FlussoMCP ha risposto HTTP {}", status.as_u16())));
        }
        if trimmed.is_empty() {
            return Ok(None);
        }
        Ok(Some(trimmed.to_owned()))
    }

    fn network_failure(&self, err: &reqwest::Error) -> Failure {
        // A connect timeout is also `is_timeout()`: check `is_connect()` first.
        if !err.is_connect() && err.is_timeout() {
            return Failure::new(
                ERR_TIMEOUT,
                "FlussoMCP è raggiungibile ma non ha risposto in tempo: la richiesta potrebbe essere stata \
                 eseguita comunque. Prima di riprovare controlla con flusso_pending_actions o \
                 flusso_action_status, per non creare un'azione doppia.",
            );
        }
        if err.is_connect() {
            Failure::new(
                ERR_UNREACHABLE,
                format!(
                    "FlussoMCP non raggiungibile su {}: avvia l'app FlussoMCP e controlla l'URL (--url / FLUSSO_URL).",
                    self.url
                ),
            )
        } else {
            Failure::new(ERR_INTERNAL, "errore di comunicazione con FlussoMCP")
        }
    }
}

/// Reads `input` line by line, forwards every message through `bridge` and writes each answer
/// as one line to `output`. Returns when `input` reaches EOF and every pending answer is written.
pub async fn run<R, W>(bridge: Arc<Bridge>, input: R, output: W) -> io::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    // The only task that touches `output`, so each line is written whole.
    let writer = tokio::spawn(async move {
        let mut output = output;
        while let Some(line) = rx.recv().await {
            output.write_all(line.as_bytes()).await?;
            output.flush().await?;
        }
        output.flush().await
    });

    let mut lines = BufReader::new(input).lines();
    while let Some(line) = lines.next_line().await? {
        if writer.is_finished() {
            break;
        }
        let bridge = Arc::clone(&bridge);
        let tx = tx.clone();
        tokio::spawn(async move {
            if let Some(mut answer) = bridge.handle_line(&line).await {
                answer.push('\n');
                // The writer is gone only if output failed; its error is reported below.
                let _ = tx.send(answer);
            }
        });
    }
    // Dropping our sender lets the writer finish once the in-flight requests have answered.
    drop(tx);
    writer.await.map_err(io::Error::other)?
}

fn error_value(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn id_of(message: &Value) -> Option<Value> {
    message.get("id").cloned()
}

/// Builds the error answer for `request`: one error object for a single request, an array of
/// errors (one per request with an `id`) for a batch. `None` when nothing needs an answer.
fn error_response(request: &Value, code: i64, message: &str) -> Option<String> {
    match request {
        Value::Array(items) => {
            let errors: Vec<Value> = items.iter().filter_map(id_of).map(|id| error_value(id, code, message)).collect();
            (!errors.is_empty()).then(|| Value::Array(errors).to_string())
        }
        single => id_of(single).map(|id| error_value(id, code, message).to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_from(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |name: &str| pairs.iter().find(|(k, _)| *k == name).map(|(_, v)| (*v).to_owned())
    }

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn defaults_to_local_endpoint_without_key() {
        let config = parse_args(args(&[]), env_from(&[])).expect("valid");
        assert_eq!(config, Config { url: DEFAULT_URL.to_owned(), key: None });
    }

    #[test]
    fn reads_environment_when_no_options() {
        let env = env_from(&[("FLUSSO_URL", "http://10.0.0.2:9000/mcp"), ("FLUSSO_API_KEY", "flusso_env")]);
        let config = parse_args(args(&[]), env).expect("valid");
        assert_eq!(config.url, "http://10.0.0.2:9000/mcp");
        assert_eq!(config.key.as_deref(), Some("flusso_env"));
    }

    #[test]
    fn command_line_overrides_environment() {
        let env = env_from(&[("FLUSSO_URL", "http://env/mcp"), ("FLUSSO_API_KEY", "flusso_env")]);
        let config = parse_args(args(&["--url", "http://cli/mcp", "--key=flusso_cli"]), env).expect("valid");
        assert_eq!(config.url, "http://cli/mcp");
        assert_eq!(config.key.as_deref(), Some("flusso_cli"));
    }

    #[test]
    fn empty_environment_values_are_ignored() {
        let env = env_from(&[("FLUSSO_URL", "  "), ("FLUSSO_API_KEY", "")]);
        let config = parse_args(args(&[]), env).expect("valid");
        assert_eq!(config.url, DEFAULT_URL);
        assert_eq!(config.key, None);
    }

    #[test]
    fn rejects_unknown_and_incomplete_arguments() {
        assert_eq!(parse_args(args(&["--verbose"]), env_from(&[])), Err(ArgError::Unknown("--verbose".to_owned())));
        assert_eq!(parse_args(args(&["--key"]), env_from(&[])), Err(ArgError::MissingValue("--key".to_owned())));
        assert_eq!(parse_args(args(&["--help"]), env_from(&[])), Err(ArgError::Help));
    }

    #[test]
    fn error_response_for_single_request_and_notification() {
        let request = json!({"jsonrpc":"2.0","id":"a","method":"ping"});
        let out = error_response(&request, ERR_UNREACHABLE, "giù").expect("answer");
        let value: Value = serde_json::from_str(&out).expect("json");
        assert_eq!(value["id"], "a");
        assert_eq!(value["error"]["code"], ERR_UNREACHABLE);

        let notification = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
        assert_eq!(error_response(&notification, ERR_UNREACHABLE, "giù"), None);
    }

    #[test]
    fn error_response_for_batch_skips_notifications() {
        let batch = json!([
            {"jsonrpc":"2.0","method":"notifications/initialized"},
            {"jsonrpc":"2.0","id":1,"method":"ping"},
            {"jsonrpc":"2.0","id":2,"method":"tools/list"}
        ]);
        let out = error_response(&batch, ERR_INTERNAL, "boom").expect("answer");
        let value: Value = serde_json::from_str(&out).expect("json");
        assert_eq!(value.as_array().map(Vec::len), Some(2));
        assert!(!out.contains('\n'));
    }
}
