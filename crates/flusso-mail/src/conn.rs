//! IMAP connection setup: TCP, implicit TLS or STARTTLS (rustls), greeting and login.

use std::fmt;
use std::io;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};
use std::time::Duration;

use async_imap::imap_proto::{Response, Status};
use async_imap::{Client, Session};
use flusso_core::backend::{BackendError, BackendResult};
use flusso_core::models::{MailAccount, MailSecurity};
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

use crate::error::{map_imap, map_io, map_login};

/// TCP connect + TLS handshake.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Server greeting / STARTTLS answer.
pub const GREETING_TIMEOUT: Duration = Duration::from_secs(15);
/// `LOGIN` (some servers delay failures on purpose).
pub const LOGIN_TIMEOUT: Duration = Duration::from_secs(20);

/// The transport under the IMAP session: plain TCP or TLS over TCP.
pub enum ImapIo {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
}

impl fmt::Debug for ImapIo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Plain(_) => f.write_str("ImapIo::Plain"),
            Self::Tls(_) => f.write_str("ImapIo::Tls"),
        }
    }
}

impl AsyncRead for ImapIo {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(s) => Pin::new(s).poll_read(cx, buf),
            Self::Tls(s) => Pin::new(s.as_mut()).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for ImapIo {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Plain(s) => Pin::new(s).poll_write(cx, buf),
            Self::Tls(s) => Pin::new(s.as_mut()).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(s) => Pin::new(s).poll_flush(cx),
            Self::Tls(s) => Pin::new(s.as_mut()).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(s) => Pin::new(s).poll_shutdown(cx),
            Self::Tls(s) => Pin::new(s.as_mut()).poll_shutdown(cx),
        }
    }
}

/// System trust store, loaded once per process.
fn native_certs() -> &'static [rustls::pki_types::CertificateDer<'static>] {
    static NATIVE: OnceLock<Vec<rustls::pki_types::CertificateDer<'static>>> = OnceLock::new();
    NATIVE.get_or_init(|| rustls_native_certs::load_native_certs().certs)
}

/// Process wide rustls configuration: Mozilla roots plus the operating system trust store.
fn tls_config() -> BackendResult<Arc<rustls::ClientConfig>> {
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    if let Some(c) = CONFIG.get() {
        return Ok(c.clone());
    }
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    for cert in native_certs() {
        // unparsable system certificates are skipped on purpose
        let _ = roots.add(cert.clone());
    }
    // ring has no post-quantum key exchange; classical TLS 1.2/1.3 is what mail servers speak.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| BackendError::Other(format!("TLS is not available: {e}")))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(CONFIG.get_or_init(|| Arc::new(config)).clone())
}

async fn tls_handshake(tcp: TcpStream, host: &str) -> BackendResult<TlsStream<TcpStream>> {
    let name = ServerName::try_from(host.to_string())
        .map_err(|_| BackendError::InvalidInput(format!("'{host}' is not a valid server name")))?;
    let connector = TlsConnector::from(tls_config()?);
    match tokio::time::timeout(CONNECT_TIMEOUT, connector.connect(name, tcp)).await {
        Err(_) => Err(BackendError::Timeout(format!("TLS handshake with {host} timed out"))),
        Ok(Err(e)) => Err(BackendError::Network(format!("TLS handshake with {host} failed: {e}"))),
        Ok(Ok(s)) => Ok(s),
    }
}

async fn tcp_connect(host: &str, port: u16) -> BackendResult<TcpStream> {
    match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect((host, port))).await {
        Err(_) => Err(BackendError::Timeout(format!("connecting to {host}:{port} timed out"))),
        Ok(Err(e)) => Err(match map_io(&e) {
            BackendError::Network(m) => BackendError::Network(format!("cannot connect to {host}:{port}: {m}")),
            other => other,
        }),
        Ok(Ok(s)) => {
            let _ = s.set_nodelay(true);
            Ok(s)
        }
    }
}

/// Reads the untagged greeting; fails on `BYE`.
async fn read_greeting(client: &mut Client<ImapIo>) -> BackendResult<()> {
    let read = tokio::time::timeout(GREETING_TIMEOUT, client.read_response())
        .await
        .map_err(|_| BackendError::Timeout("the server did not send its greeting".into()))?
        .map_err(|e| map_io(&e))?;
    match read {
        None => Err(BackendError::Network("the server closed the connection before greeting".into())),
        Some(resp) => match resp.parsed() {
            Response::Data { status: Status::Bye, .. } => {
                Err(BackendError::Network("the server refused the connection (BYE)".into()))
            }
            _ => Ok(()),
        },
    }
}

/// Opens an authenticated IMAP session for the account.
pub async fn connect(account: &MailAccount, secret: &str) -> BackendResult<Session<ImapIo>> {
    let host = account.imap_host.trim();
    if host.is_empty() {
        return Err(BackendError::InvalidInput("the IMAP server is not configured".into()));
    }
    let tcp = tcp_connect(host, account.imap_port).await?;
    let client = match account.imap_security {
        MailSecurity::Tls => {
            let tls = tls_handshake(tcp, host).await?;
            let mut c = Client::new(ImapIo::Tls(Box::new(tls)));
            read_greeting(&mut c).await?;
            c
        }
        MailSecurity::None => {
            let mut c = Client::new(ImapIo::Plain(tcp));
            read_greeting(&mut c).await?;
            c
        }
        MailSecurity::Starttls => {
            let mut c = Client::new(ImapIo::Plain(tcp));
            read_greeting(&mut c).await?;
            tokio::time::timeout(GREETING_TIMEOUT, c.run_command_and_check_ok("STARTTLS", None))
                .await
                .map_err(|_| BackendError::Timeout("STARTTLS timed out".into()))?
                .map_err(|e| match e {
                    async_imap::error::Error::No(_) | async_imap::error::Error::Bad(_) => {
                        BackendError::Unsupported("the server does not support STARTTLS".into())
                    }
                    other => map_imap(other),
                })?;
            let ImapIo::Plain(tcp) = c.into_inner() else {
                return Err(BackendError::Other("unexpected transport state".into()));
            };
            let tls = tls_handshake(tcp, host).await?;
            Client::new(ImapIo::Tls(Box::new(tls)))
        }
    };
    let login = tokio::time::timeout(LOGIN_TIMEOUT, client.login(account.username.trim(), secret))
        .await
        .map_err(|_| BackendError::Timeout("IMAP login timed out".into()))?;
    match login {
        Ok(session) => Ok(session),
        Err((e, _client)) => Err(map_login(e)),
    }
}

/// Human readable transport name for connection reports.
pub fn security_label(s: MailSecurity) -> &'static str {
    match s {
        MailSecurity::Tls => "TLS",
        MailSecurity::Starttls => "STARTTLS",
        MailSecurity::None => "senza cifratura",
    }
}

/// TLS parameters for lettre, trusting the same roots as the IMAP side.
pub fn lettre_tls_parameters(host: &str) -> BackendResult<lettre::transport::smtp::client::TlsParameters> {
    use lettre::transport::smtp::client::{Certificate, TlsParameters};
    let mut builder = TlsParameters::builder(host.to_string());
    for cert in native_certs() {
        if let Ok(c) = Certificate::from_der(cert.as_ref().to_vec()) {
            builder = builder.add_root_certificate(c);
        }
    }
    builder.build_rustls().map_err(|e| BackendError::Network(format!("cannot prepare TLS for {host}: {e}")))
}
