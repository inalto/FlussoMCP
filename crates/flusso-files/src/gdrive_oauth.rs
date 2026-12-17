//! Google OAuth for installed apps (RFC 8252): authorization code + PKCE (S256) with a
//! loopback redirect on `127.0.0.1:<random port>`.
//!
//! Flow used by the desktop shell:
//! 1. [`OAuthFlows::start`] binds the loopback listener, builds the consent URL and returns it
//!    (the shell opens it in the system browser);
//! 2. [`OAuthFlows::complete`] waits (up to 5 minutes) for Google to redirect the browser to
//!    the listener, exchanges the code for tokens and returns [`GdriveAuthorized`] whose
//!    `secret` is the JSON to store in the vault under `folder:<id>` ([`GdriveSecret`]);
//! 3. [`OAuthFlows::cancel`] drops a flow (and its listener).
//!
//! Scope: `https://www.googleapis.com/auth/drive`. The narrower `drive.file` only covers files
//! created by the app, so it cannot read or organise the user's existing files, which is the
//! whole point of a Drive folder here. Read-only folders are still enforced by FlussoMCP.

use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use flusso_core::models::GdriveOAuthStart;
use flusso_core::{BackendError, BackendResult, Timestamp};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use url::Url;

use crate::http::{self, HttpClients, map_reqwest, read_capped};

/// OAuth scope requested (full Drive access; see the module docs).
pub const GDRIVE_SCOPE: &str = "https://www.googleapis.com/auth/drive";
/// How long [`OAuthFlows::complete`] waits for the browser redirect.
pub const OAUTH_WAIT: Duration = Duration::from_secs(5 * 60);
/// Flows not completed within this time are discarded.
const FLOW_MAX_AGE: Duration = Duration::from_secs(30 * 60);
/// Refresh the access token when it expires within this margin.
pub(crate) const EXPIRY_MARGIN_SECS: i64 = 60;

/// Google endpoints (overridable for tests).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GdriveEndpoints {
    pub auth_url: String,
    pub token_url: String,
    /// Drive API v3 base, e.g. `https://www.googleapis.com/drive/v3`.
    pub api_base: String,
    /// Upload base, e.g. `https://www.googleapis.com/upload/drive/v3`.
    pub upload_base: String,
}

impl Default for GdriveEndpoints {
    fn default() -> Self {
        Self {
            auth_url: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token_url: "https://oauth2.googleapis.com/token".into(),
            api_base: "https://www.googleapis.com/drive/v3".into(),
            upload_base: "https://www.googleapis.com/upload/drive/v3".into(),
        }
    }
}

impl GdriveEndpoints {
    /// Every endpoint under one base URL (`<base>/auth`, `<base>/token`, `<base>/drive/v3`,
    /// `<base>/upload/drive/v3`): handy for a mock server.
    pub fn with_base(base: &str) -> Self {
        let base = base.trim_end_matches('/');
        Self {
            auth_url: format!("{base}/auth"),
            token_url: format!("{base}/token"),
            api_base: format!("{base}/drive/v3"),
            upload_base: format!("{base}/upload/drive/v3"),
        }
    }
}

/// The folder secret of a Google Drive folder (JSON stored in the vault).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GdriveSecret {
    pub client_secret: String,
    pub refresh_token: String,
    #[serde(default)]
    pub access_token: Option<String>,
    /// When `access_token` expires.
    #[serde(default)]
    pub expiry: Option<Timestamp>,
    #[serde(default)]
    pub scope: Option<String>,
}

impl std::fmt::Debug for GdriveSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GdriveSecret")
            .field("client_secret", &"<redacted>")
            .field("refresh_token", &"<redacted>")
            .field("access_token", &self.access_token.as_ref().map(|_| "<redacted>"))
            .field("expiry", &self.expiry)
            .field("scope", &self.scope)
            .finish()
    }
}

impl GdriveSecret {
    pub fn parse(json: &str) -> BackendResult<Self> {
        let secret: Self = serde_json::from_str(json).map_err(|_| {
            BackendError::Secret("the stored Google credential is not valid: connect the account again".into())
        })?;
        if secret.refresh_token.is_empty() {
            return Err(BackendError::Secret("the stored Google credential has no refresh token".into()));
        }
        Ok(secret)
    }

    pub fn to_json(&self) -> BackendResult<String> {
        serde_json::to_string(self).map_err(|e| BackendError::Other(format!("cannot serialise the credential: {e}")))
    }

    /// The access token if it is still valid for at least the refresh margin.
    pub fn valid_access_token(&self, now: Timestamp) -> Option<&str> {
        let token = self.access_token.as_deref().filter(|t| !t.is_empty())?;
        let expiry = self.expiry?;
        (expiry - now > chrono::Duration::seconds(EXPIRY_MARGIN_SECS)).then_some(token)
    }
}

/// Result of [`OAuthFlows::complete`].
#[derive(Clone, PartialEq, Eq)]
pub struct GdriveAuthorized {
    pub account_email: Option<String>,
    /// JSON of a [`GdriveSecret`], to store under `folder_secret_ref(folder_id)`.
    pub secret: String,
}

impl std::fmt::Debug for GdriveAuthorized {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GdriveAuthorized")
            .field("account_email", &self.account_email)
            .field("secret", &"<redacted>")
            .finish()
    }
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    expires_in: Option<i64>,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    scope: Option<String>,
}

#[derive(Deserialize)]
struct OAuthErrorBody {
    error: String,
    #[serde(default)]
    error_description: Option<String>,
}

/// POSTs a form to the token endpoint and decodes the answer.
async fn token_request(
    client: &reqwest::Client,
    token_url: &str,
    form: &[(&str, &str)],
) -> BackendResult<TokenResponse> {
    let resp = client.post(token_url).form(form).send().await.map_err(map_reqwest)?;
    let status = resp.status();
    let (body, _) = read_capped(resp, 256 * 1024).await?;
    if status.is_success() {
        return serde_json::from_slice(&body)
            .map_err(|e| BackendError::Protocol(format!("unexpected answer from the Google token endpoint: {e}")));
    }
    let err: Option<OAuthErrorBody> = serde_json::from_slice(&body).ok();
    let (code, description) = match &err {
        Some(e) => (e.error.as_str(), e.error_description.clone().unwrap_or_default()),
        None => ("", String::new()),
    };
    Err(match code {
        "invalid_grant" => {
            BackendError::AuthFailed("Google authorization expired or was revoked: connect the account again".into())
        }
        "invalid_client" | "unauthorized_client" => {
            BackendError::AuthFailed("Google rejected the client ID or client secret".into())
        }
        "" => http::status_error(status, "the Google token endpoint", None),
        other => BackendError::AuthFailed(format!("Google token error: {other} {description}").trim().to_owned()),
    })
}

/// Uses the refresh token to obtain a new access token.
pub(crate) async fn refresh_access_token(
    client: &reqwest::Client,
    endpoints: &GdriveEndpoints,
    client_id: &str,
    secret: &GdriveSecret,
) -> BackendResult<GdriveSecret> {
    let form = [
        ("client_id", client_id),
        ("client_secret", secret.client_secret.as_str()),
        ("refresh_token", secret.refresh_token.as_str()),
        ("grant_type", "refresh_token"),
    ];
    let token = token_request(client, &endpoints.token_url, &form).await?;
    Ok(GdriveSecret {
        client_secret: secret.client_secret.clone(),
        // Google normally keeps the same refresh token; adopt a rotated one if sent.
        refresh_token: token.refresh_token.filter(|t| !t.is_empty()).unwrap_or_else(|| secret.refresh_token.clone()),
        expiry: Some(expiry_from(token.expires_in)),
        access_token: Some(token.access_token),
        scope: token.scope.or_else(|| secret.scope.clone()),
    })
}

fn expiry_from(expires_in: Option<i64>) -> Timestamp {
    flusso_core::now() + chrono::Duration::seconds(expires_in.unwrap_or(3600).clamp(0, 24 * 3600))
}

/// Email of the authorized account (Drive `about`), `None` if it cannot be read.
pub(crate) async fn fetch_account_email(
    client: &reqwest::Client,
    endpoints: &GdriveEndpoints,
    access_token: &str,
) -> Option<String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct User {
        email_address: Option<String>,
    }
    #[derive(Deserialize)]
    struct About {
        user: Option<User>,
    }
    let resp = client
        .get(format!("{}/about", endpoints.api_base))
        .query(&[("fields", "user(emailAddress)")])
        .bearer_auth(access_token)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let (body, _) = read_capped(resp, 64 * 1024).await.ok()?;
    serde_json::from_slice::<About>(&body).ok()?.user?.email_address
}

// ---------------------------------------------------------------------------------------------
// Flows
// ---------------------------------------------------------------------------------------------

/// Pending OAuth flows. `Clone + Send + Sync`: share one instance in the app state.
#[derive(Clone)]
pub struct OAuthFlows {
    inner: Arc<Inner>,
}

struct Inner {
    flows: Mutex<HashMap<String, Flow>>,
    endpoints: GdriveEndpoints,
    http: HttpClients,
    wait: Duration,
}

struct Flow {
    client_id: String,
    client_secret: String,
    verifier: String,
    redirect_uri: String,
    created: Instant,
    rx: Option<oneshot::Receiver<BackendResult<String>>>,
    listener: tokio::task::AbortHandle,
}

impl Drop for Flow {
    fn drop(&mut self) {
        self.listener.abort();
    }
}

impl std::fmt::Debug for OAuthFlows {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthFlows").field("pending", &self.lock().len()).finish()
    }
}

impl Default for OAuthFlows {
    fn default() -> Self {
        Self::new()
    }
}

impl OAuthFlows {
    pub fn new() -> Self {
        Self::with_endpoints(GdriveEndpoints::default())
    }

    pub fn with_endpoints(endpoints: GdriveEndpoints) -> Self {
        Self::with_endpoints_and_wait(endpoints, OAUTH_WAIT)
    }

    /// Custom wait for [`Self::complete`] (tests).
    pub fn with_endpoints_and_wait(endpoints: GdriveEndpoints, wait: Duration) -> Self {
        Self {
            inner: Arc::new(Inner { flows: Mutex::new(HashMap::new()), endpoints, http: HttpClients::default(), wait }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Flow>> {
        self.inner.flows.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Starts a flow: binds the loopback listener and returns the consent URL. Does not open
    /// the browser.
    pub async fn start(&self, client_id: &str, client_secret: &str) -> BackendResult<GdriveOAuthStart> {
        let client_id = client_id.trim();
        let client_secret = client_secret.trim();
        if client_id.is_empty() || client_secret.is_empty() {
            return Err(BackendError::InvalidInput("client ID and client secret are required".into()));
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|e| BackendError::Other(format!("cannot open the local port for the authorization: {e}")))?;
        let port = listener.local_addr().map_err(|e| BackendError::Other(e.to_string()))?.port();
        let redirect_uri = format!("http://127.0.0.1:{port}");
        let verifier = URL_SAFE_NO_PAD.encode(http::random_bytes::<48>()?);
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let state = http::random_hex::<16>()?;

        let mut url = Url::parse(&self.inner.endpoints.auth_url)
            .map_err(|e| BackendError::InvalidInput(format!("invalid authorization endpoint: {e}")))?;
        url.query_pairs_mut()
            .append_pair("client_id", client_id)
            .append_pair("redirect_uri", &redirect_uri)
            .append_pair("response_type", "code")
            .append_pair("scope", GDRIVE_SCOPE)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("state", &state)
            .append_pair("access_type", "offline")
            // Always ask for consent so Google returns a refresh token.
            .append_pair("prompt", "consent");

        let (tx, rx) = oneshot::channel();
        let serve_for = self.inner.wait + Duration::from_secs(60);
        let task = tokio::spawn(serve_redirect(listener, state, tx, serve_for));
        let flow_id = flusso_core::new_id();
        let mut flows = self.lock();
        flows.retain(|_, f| f.created.elapsed() < FLOW_MAX_AGE);
        flows.insert(
            flow_id.clone(),
            Flow {
                client_id: client_id.to_owned(),
                client_secret: client_secret.to_owned(),
                verifier,
                redirect_uri,
                created: Instant::now(),
                rx: Some(rx),
                listener: task.abort_handle(),
            },
        );
        Ok(GdriveOAuthStart { flow_id, auth_url: url.to_string() })
    }

    /// Waits for the browser redirect (up to 5 minutes, then `Timeout`), exchanges the code and
    /// returns the secret to store.
    pub async fn complete(&self, flow_id: &str) -> BackendResult<GdriveAuthorized> {
        let (rx, client_id, client_secret, verifier, redirect_uri) = {
            let mut flows = self.lock();
            let flow = flows
                .get_mut(flow_id)
                .ok_or_else(|| BackendError::NotFound("authorization flow not found or expired: start again".into()))?;
            let rx = flow.rx.take().ok_or_else(|| {
                BackendError::InvalidInput("this authorization flow is already being completed".into())
            })?;
            (rx, flow.client_id.clone(), flow.client_secret.clone(), flow.verifier.clone(), flow.redirect_uri.clone())
        };
        let outcome = tokio::time::timeout(self.inner.wait, rx).await;
        // Whatever happened, the flow is over: drop it (this also stops the listener).
        self.lock().remove(flow_id);
        let code = match outcome {
            Err(_) => {
                return Err(BackendError::Timeout(
                    "no answer from the browser: the authorization was not completed in time".into(),
                ));
            }
            Ok(Err(_)) => return Err(BackendError::Other("the authorization was cancelled".into())),
            Ok(Ok(result)) => result?,
        };
        let client = self.inner.http.google()?;
        let form = [
            ("code", code.as_str()),
            ("client_id", client_id.as_str()),
            ("client_secret", client_secret.as_str()),
            ("redirect_uri", redirect_uri.as_str()),
            ("grant_type", "authorization_code"),
            ("code_verifier", verifier.as_str()),
        ];
        let token = token_request(client, &self.inner.endpoints.token_url, &form).await?;
        let refresh_token = token.refresh_token.filter(|t| !t.is_empty()).ok_or_else(|| {
            BackendError::Secret(
                "Google did not return a refresh token: remove FlussoMCP from the account's third-party access and retry"
                    .into(),
            )
        })?;
        let account_email = fetch_account_email(client, &self.inner.endpoints, &token.access_token).await;
        let secret = GdriveSecret {
            client_secret,
            refresh_token,
            expiry: Some(expiry_from(token.expires_in)),
            access_token: Some(token.access_token),
            scope: token.scope,
        };
        Ok(GdriveAuthorized { account_email, secret: secret.to_json()? })
    }

    /// Cancels a pending flow (a concurrent [`Self::complete`] returns an error).
    pub fn cancel(&self, flow_id: &str) {
        self.lock().remove(flow_id);
    }

    /// Number of flows not yet completed or cancelled.
    pub fn pending(&self) -> usize {
        self.lock().len()
    }
}

/// Accepts connections on the loopback listener until a valid redirect arrives.
async fn serve_redirect(
    listener: TcpListener,
    state: String,
    tx: oneshot::Sender<BackendResult<String>>,
    serve_for: Duration,
) {
    let accept_loop = async {
        loop {
            let Ok((stream, _)) = listener.accept().await else { continue };
            if let Some(result) = handle_connection(stream, &state).await {
                return result;
            }
        }
    };
    if let Ok(result) = tokio::time::timeout(serve_for, accept_loop).await {
        let _ = tx.send(result);
    }
}

/// Handles one HTTP request. `Some` when the flow is decided (code or error from Google).
async fn handle_connection(mut stream: TcpStream, state: &str) -> Option<BackendResult<String>> {
    let mut buf = Vec::with_capacity(2048);
    let read = tokio::time::timeout(Duration::from_secs(10), async {
        let mut chunk = [0u8; 2048];
        while buf.len() < 16 * 1024 && !buf.windows(4).any(|w| w == b"\r\n\r\n") {
            match stream.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
        }
    })
    .await;
    if read.is_err() {
        return None;
    }
    let request = String::from_utf8_lossy(&buf);
    let target = request.lines().next().and_then(|line| {
        let mut parts = line.split_whitespace();
        (parts.next() == Some("GET")).then(|| parts.next()).flatten()
    });
    let Some(target) = target else {
        respond(&mut stream, 400, &page_invalid()).await;
        return None;
    };
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path != "/" {
        respond(&mut stream, 404, &page_invalid()).await;
        return None;
    }
    let params: HashMap<String, String> = url::form_urlencoded::parse(query.as_bytes()).into_owned().collect();
    if params.get("state").map(String::as_str) != Some(state) {
        respond(&mut stream, 400, &page_invalid()).await;
        return None;
    }
    if let Some(error) = params.get("error") {
        respond(&mut stream, 200, &page_denied()).await;
        let msg = if error == "access_denied" {
            "access was denied on the Google consent page".to_owned()
        } else {
            format!("Google returned an error: {error}")
        };
        return Some(Err(BackendError::AuthFailed(msg)));
    }
    match params.get("code").filter(|c| !c.is_empty()) {
        Some(code) => {
            respond(&mut stream, 200, &page_ok()).await;
            Some(Ok(code.clone()))
        }
        None => {
            respond(&mut stream, 400, &page_invalid()).await;
            None
        }
    }
}

async fn respond(stream: &mut TcpStream, status: u16, body: &str) {
    let reason = match status {
        200 => "OK",
        404 => "Not Found",
        _ => "Bad Request",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(body.as_bytes()).await;
    let _ = stream.shutdown().await;
}

const PAGE_STYLE: &str = "body{font-family:system-ui,-apple-system,'Segoe UI',sans-serif;background:#F4F7F8;color:#1C232E;display:flex;align-items:center;justify-content:center;min-height:100vh;margin:0}main{background:#fff;border-radius:16px;padding:40px 48px;max-width:440px;box-shadow:0 8px 30px rgba(28,35,46,.08);text-align:center}h1{font-size:22px;margin:0 0 12px;color:#0B6E79}p{line-height:1.5;margin:0 0 8px}small{color:#5B6675}@media(prefers-color-scheme:dark){body{background:#1C232E;color:#E8EDF0}main{background:#252E3B}h1{color:#4FC3CC}small{color:#9AA6B2}}";

/// Small self-contained page shown in the browser after the redirect (Italian, then English).
fn page(title: &str, text: &str, english: &str) -> String {
    format!(
        "<!doctype html><html lang=\"it\"><head><meta charset=\"utf-8\"><title>FlussoMCP</title><style>{PAGE_STYLE}</style></head>\
         <body><main><h1>{title}</h1><p>{text}</p><small>{english}</small></main></body></html>"
    )
}

fn page_ok() -> String {
    page(
        "Google Drive collegato",
        "Puoi chiudere questa finestra e tornare a FlussoMCP.",
        "Google Drive connected. You can close this window and return to FlussoMCP.",
    )
}

fn page_denied() -> String {
    page(
        "Autorizzazione non concessa",
        "FlussoMCP non ha ricevuto l'accesso a Google Drive. Puoi chiudere questa finestra e riprovare dall'app.",
        "Access was not granted. Close this window and try again from the app.",
    )
}

fn page_invalid() -> String {
    page(
        "Richiesta non valida",
        "Questo indirizzo serve solo a completare il collegamento di Google Drive avviato da FlussoMCP.",
        "This address only completes a Google Drive connection started by FlussoMCP.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_complete() {
        for page in [page_ok(), page_denied(), page_invalid()] {
            assert!(page.starts_with("<!doctype html>") && page.ends_with("</html>"));
            assert!(page.contains(PAGE_STYLE));
        }
    }

    #[test]
    fn secret_round_trip_and_redaction() {
        let s = GdriveSecret {
            client_secret: "cs".into(),
            refresh_token: "rt".into(),
            access_token: Some("at".into()),
            expiry: Some(flusso_core::now() + chrono::Duration::seconds(600)),
            scope: Some(GDRIVE_SCOPE.into()),
        };
        let json = s.to_json().unwrap();
        assert_eq!(GdriveSecret::parse(&json).unwrap(), s);
        assert_eq!(s.valid_access_token(flusso_core::now()), Some("at"));
        assert_eq!(s.valid_access_token(flusso_core::now() + chrono::Duration::seconds(590)), None);
        let dbg = format!("{s:?}");
        assert!(!dbg.contains("\"cs\"") && !dbg.contains("rt\"") && dbg.contains("redacted"));
        assert!(GdriveSecret::parse("{}").is_err());
        assert!(GdriveSecret::parse(r#"{"client_secret":"a","refresh_token":""}"#).is_err());
        let a = GdriveAuthorized { account_email: None, secret: json };
        assert!(!format!("{a:?}").contains("refresh_token"));
    }

    #[test]
    fn endpoints_with_base() {
        let e = GdriveEndpoints::with_base("http://127.0.0.1:9/");
        assert_eq!(e.token_url, "http://127.0.0.1:9/token");
        assert_eq!(e.api_base, "http://127.0.0.1:9/drive/v3");
    }
}
