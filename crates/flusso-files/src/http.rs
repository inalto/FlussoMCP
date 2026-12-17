//! Shared HTTP plumbing: client construction (rustls + ring, no OpenSSL), error mapping and
//! capped body reads.

use std::sync::OnceLock;
use std::time::Duration;

use flusso_core::backend::DEFAULT_NETWORK_TIMEOUT;
use flusso_core::{BackendError, BackendResult};
use reqwest::{Client, Response, StatusCode, redirect};

/// Connection establishment timeout (DNS + TCP + TLS).
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Hard cap on any body this crate reads into memory.
pub const MAX_BODY_BYTES: u64 = 64 * 1024 * 1024;

const USER_AGENT: &str = concat!("FlussoMCP/", env!("CARGO_PKG_VERSION"));

/// Lazily built HTTP clients, shared by every call of a backend.
#[derive(Debug, Default)]
pub struct HttpClients {
    /// WebDAV: redirects are not followed (a 301 would turn PROPFIND/MOVE into GET).
    dav: OnceLock<Result<Client, String>>,
    /// Google APIs: default redirect policy (media downloads may redirect).
    google: OnceLock<Result<Client, String>>,
}

impl HttpClients {
    pub fn dav(&self) -> BackendResult<&Client> {
        self.dav.get_or_init(|| build(redirect::Policy::none())).as_ref().map_err(|e| BackendError::Other(e.clone()))
    }

    pub fn google(&self) -> BackendResult<&Client> {
        self.google
            .get_or_init(|| build(redirect::Policy::limited(5)))
            .as_ref()
            .map_err(|e| BackendError::Other(e.clone()))
    }
}

fn build(policy: redirect::Policy) -> Result<Client, String> {
    // reqwest is compiled without a bundled crypto provider: use ring (pure Rust + asm, no
    // cmake/NASM needed on Windows). Installing fails harmlessly if a provider is already set.
    // The ring provider is deprecated only because it lacks post-quantum key exchange; classic
    // TLS 1.2/1.3 is what WebDAV servers and Google speak today.
    crate::install_crypto_provider();
    Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(DEFAULT_NETWORK_TIMEOUT)
        .redirect(policy)
        .build()
        .map_err(|e| format!("cannot initialise the HTTP client: {e}"))
}

/// Timeout for a transfer of `bytes`: the default plus one second per 256 KiB (slow uplinks).
pub fn transfer_timeout(bytes: u64) -> Duration {
    DEFAULT_NETWORK_TIMEOUT + Duration::from_secs(bytes / (256 * 1024))
}

/// Maps a transport error. reqwest messages contain the URL (paths only: credentials travel in
/// headers), never secrets.
pub fn map_reqwest(err: reqwest::Error) -> BackendError {
    if err.is_timeout() {
        BackendError::Timeout("the server did not answer in time".into())
    } else if err.is_connect() {
        BackendError::Network(format!("cannot connect to the server: {}", source_chain(&err)))
    } else if err.is_decode() || err.is_body() {
        BackendError::Protocol(format!("invalid response: {}", source_chain(&err)))
    } else {
        BackendError::Network(source_chain(&err))
    }
}

fn source_chain(err: &dyn std::error::Error) -> String {
    let mut out = err.to_string();
    let mut cur = err.source();
    while let Some(e) = cur {
        out.push_str(": ");
        out.push_str(&e.to_string());
        cur = e.source();
    }
    out
}

/// Generic mapping of an unexpected HTTP status. `what` names the resource for messages.
pub fn status_error(status: StatusCode, what: &str, detail: Option<&str>) -> BackendError {
    let extra = detail.filter(|d| !d.trim().is_empty()).map(|d| format!(" ({})", d.trim())).unwrap_or_default();
    match status.as_u16() {
        401 => BackendError::AuthFailed(format!("the server rejected the credentials{extra}")),
        403 => BackendError::PermissionDenied(format!("access to {what} denied{extra}")),
        404 | 410 => BackendError::NotFound(what.to_owned()),
        409 => BackendError::NotFound(format!("the parent folder of {what} does not exist{extra}")),
        412 => BackendError::AlreadyExists(what.to_owned()),
        413 => BackendError::TooLarge(format!("{what} is too large for the server{extra}")),
        423 => BackendError::PermissionDenied(format!("{what} is locked by another user or application")),
        429 => BackendError::Network(format!("too many requests, retry later{extra}")),
        507 => BackendError::TooLarge(format!("insufficient storage on the server{extra}")),
        502..=504 => BackendError::Network(format!("server temporarily unavailable (HTTP {status}){extra}")),
        s if (300..400).contains(&s) => BackendError::InvalidInput(format!(
            "the server redirected the request (HTTP {status}): check the address{extra}"
        )),
        _ => BackendError::Protocol(format!("unexpected answer HTTP {status} for {what}{extra}")),
    }
}

/// Reads at most `max` bytes of a response body. Returns the data and whether more was
/// available (the rest is not downloaded).
pub async fn read_capped(mut resp: Response, max: u64) -> BackendResult<(Vec<u8>, bool)> {
    let max = max.min(MAX_BODY_BYTES);
    let max_usize = usize::try_from(max).unwrap_or(usize::MAX);
    let mut out: Vec<u8> = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(map_reqwest)? {
        let room = max_usize.saturating_sub(out.len());
        if chunk.len() > room {
            out.extend_from_slice(&chunk[..room]);
            return Ok((out, true));
        }
        out.extend_from_slice(&chunk);
    }
    Ok((out, false))
}

/// Reads a (small) text body for error messages, never failing.
pub async fn error_text(resp: Response) -> String {
    match read_capped(resp, 16 * 1024).await {
        Ok((data, _)) => String::from_utf8_lossy(&data).into_owned(),
        Err(_) => String::new(),
    }
}

/// Cryptographically random bytes.
pub fn random_bytes<const N: usize>() -> BackendResult<[u8; N]> {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).map_err(|e| BackendError::Other(format!("system random generator unavailable: {e}")))?;
    Ok(buf)
}

/// Random lowercase hex string of `2 * N` characters.
pub fn random_hex<const N: usize>() -> BackendResult<String> {
    Ok(random_bytes::<N>()?.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_mapping() {
        let code = |s: u16| status_error(StatusCode::from_u16(s).unwrap(), "x", None).code();
        assert_eq!(code(401), "auth_failed");
        assert_eq!(code(403), "permission_denied");
        assert_eq!(code(404), "not_found");
        assert_eq!(code(409), "not_found");
        assert_eq!(code(412), "already_exists");
        assert_eq!(code(413), "too_large");
        assert_eq!(code(423), "permission_denied");
        assert_eq!(code(507), "too_large");
        assert_eq!(code(503), "network");
        assert_eq!(code(301), "invalid_input");
        assert_eq!(code(500), "protocol");
    }

    #[test]
    fn randomness() {
        let a = random_hex::<16>().unwrap();
        let b = random_hex::<16>().unwrap();
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
        assert!(transfer_timeout(10 * 1024 * 1024) > DEFAULT_NETWORK_TIMEOUT);
    }
}
