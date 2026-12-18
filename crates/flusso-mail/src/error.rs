//! Mapping of IMAP / SMTP / I/O failures to [`BackendError`].

use async_imap::error::Error as ImapError;
use flusso_core::backend::BackendError;

/// async-imap reports refusals as `outcome: ResponseOutcome { .. information: Some("text") }`;
/// extracts the server text so messages stay readable.
pub fn readable_outcome(text: &str) -> String {
    const MARK: &str = "information: Some(\"";
    if let Some(start) = text.find(MARK) {
        let rest = &text[start + MARK.len()..];
        if let Some(end) = rest.rfind("\")") {
            return rest[..end].replace("\\\"", "\"");
        }
    }
    text.trim().to_string()
}

/// Classifies the text of a tagged `NO` answer.
pub fn classify_no(text: &str) -> BackendError {
    let text = &readable_outcome(text);
    let t = text.to_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|n| t.contains(n));
    if has(&[
        "authenticationfailed",
        "invalid credentials",
        "login failed",
        "authentication failed",
        "invalid login",
        "logon failure",
        "application-specific password",
        "authorizationfailed",
        "wrong password",
    ]) {
        BackendError::AuthFailed(text.trim().to_string())
    } else if has(&[
        "nonexistent",
        "does not exist",
        "doesn't exist",
        "unknown mailbox",
        "no such mailbox",
        "trycreate",
        "mailbox not found",
        "folder not found",
        "unknown folder",
        "no such folder",
    ]) {
        BackendError::NotFound(text.trim().to_string())
    } else if has(&["noperm", "permission denied", "access denied", "not permitted"]) {
        BackendError::PermissionDenied(text.trim().to_string())
    } else if has(&["unavailable", "too many", "inuse", "try again", "temporar"]) {
        BackendError::Network(text.trim().to_string())
    } else if has(&["overquota", "over quota", "quota exceeded", "too large", "toobig"]) {
        BackendError::TooLarge(text.trim().to_string())
    } else {
        BackendError::Protocol(format!("the server refused the command: {}", text.trim()))
    }
}

/// Maps an I/O error of the socket or TLS layer.
pub fn map_io(e: &std::io::Error) -> BackendError {
    use std::io::ErrorKind::*;
    match e.kind() {
        TimedOut | WouldBlock => BackendError::Timeout(e.to_string()),
        _ => BackendError::Network(e.to_string()),
    }
}

/// Maps an error of an authenticated IMAP command.
pub fn map_imap(e: ImapError) -> BackendError {
    match e {
        ImapError::Io(io) => map_io(&io),
        ImapError::ConnectionLost => BackendError::Network("the server closed the connection".into()),
        ImapError::No(text) => classify_no(&text),
        ImapError::Bad(text) => {
            BackendError::Protocol(format!("the server rejected the command: {}", readable_outcome(&text)))
        }
        ImapError::Parse(p) => BackendError::Protocol(format!("unexpected server answer: {p}")),
        ImapError::Validate(v) => BackendError::InvalidInput(format!("value not allowed in an IMAP command: {v}")),
        ImapError::Append => BackendError::Protocol("the server did not accept the message upload".into()),
        other => BackendError::Protocol(format!("IMAP error: {other}")),
    }
}

/// Maps an error of the `LOGIN` command: any refusal is an authentication problem.
pub fn map_login(e: ImapError) -> BackendError {
    match e {
        ImapError::No(text) => match classify_no(&text) {
            BackendError::Protocol(_) | BackendError::NotFound(_) | BackendError::PermissionDenied(_) => {
                BackendError::AuthFailed(readable_outcome(&text))
            }
            other => other,
        },
        ImapError::Bad(text) => {
            BackendError::AuthFailed(format!("login rejected by the server: {}", readable_outcome(&text)))
        }
        other => map_imap(other),
    }
}

/// Maps an SMTP transport error.
pub fn map_smtp(e: &lettre::transport::smtp::Error) -> BackendError {
    let text = e.to_string();
    if e.is_timeout() {
        return BackendError::Timeout(format!("SMTP: {text}"));
    }
    if let Some(code) = e.status() {
        let n = code.to_string();
        return match n.as_str() {
            "535" | "534" | "538" | "530" | "454" => BackendError::AuthFailed(format!("SMTP: {text}")),
            "552" => BackendError::TooLarge(format!("SMTP: {text}")),
            _ if e.is_permanent() => BackendError::Protocol(format!("SMTP rejected the message: {text}")),
            _ => BackendError::Network(format!("SMTP temporary failure: {text}")),
        };
    }
    if e.is_tls() {
        return BackendError::Network(format!("SMTP TLS error: {text}"));
    }
    BackendError::Network(format!("SMTP: {text}"))
}

/// Note added to send failures whose outcome cannot be known.
pub const DELIVERY_UNKNOWN_NOTE: &str = "the connection failed without a reply from the SMTP server, so the \
    message may or may not have been delivered: check the Sent folder or ask the recipient before sending it again";

/// Whether the error proves that nothing was handed to the server (refused / unreachable host).
fn never_connected(e: &(dyn std::error::Error + 'static)) -> bool {
    let mut cur: Option<&(dyn std::error::Error + 'static)> = Some(e);
    while let Some(err) = cur {
        if let Some(io) = err.downcast_ref::<std::io::Error>() {
            use std::io::ErrorKind as K;
            if matches!(
                io.kind(),
                K::ConnectionRefused | K::AddrNotAvailable | K::NotFound | K::HostUnreachable | K::NetworkUnreachable
            ) {
                return true;
            }
        }
        cur = err.source();
    }
    false
}

/// Maps the error of an SMTP delivery. Only a reply with a status code (4xx / 5xx) is a
/// definitive failure: a timeout or a dropped connection may come after the server already
/// accepted the message (e.g. while waiting for the answer to the final `.` of DATA), so those
/// say that the outcome is unknown, to avoid a duplicate send.
pub fn map_smtp_send(e: &lettre::transport::smtp::Error) -> BackendError {
    let mapped = map_smtp(e);
    let ambiguous = e.status().is_none() && !e.is_tls() && !e.is_client() && !never_connected(e);
    if !ambiguous {
        return mapped;
    }
    match mapped {
        BackendError::Timeout(m) => BackendError::Timeout(format!("{m}; {DELIVERY_UNKNOWN_NOTE}")),
        BackendError::Network(m) => BackendError::Network(format!("{m}; {DELIVERY_UNKNOWN_NOTE}")),
        other => other,
    }
}

/// Prefixes the message of an error with the protocol it came from, keeping its kind.
pub fn with_context(e: BackendError, ctx: &str) -> BackendError {
    let f = |m: String| format!("{ctx}: {m}");
    match e {
        BackendError::AuthFailed(m) => BackendError::AuthFailed(f(m)),
        BackendError::NotFound(m) => BackendError::NotFound(f(m)),
        BackendError::PermissionDenied(m) => BackendError::PermissionDenied(f(m)),
        BackendError::ReadOnly(m) => BackendError::ReadOnly(f(m)),
        BackendError::PathEscapesRoot(m) => BackendError::PathEscapesRoot(f(m)),
        BackendError::AlreadyExists(m) => BackendError::AlreadyExists(f(m)),
        BackendError::Timeout(m) => BackendError::Timeout(f(m)),
        BackendError::Network(m) => BackendError::Network(f(m)),
        BackendError::InvalidInput(m) => BackendError::InvalidInput(f(m)),
        BackendError::TooLarge(m) => BackendError::TooLarge(f(m)),
        BackendError::Unsupported(m) => BackendError::Unsupported(f(m)),
        BackendError::Protocol(m) => BackendError::Protocol(f(m)),
        BackendError::Secret(m) => BackendError::Secret(f(m)),
        BackendError::Other(m) => BackendError::Other(f(m)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_answers_are_classified() {
        assert!(matches!(
            classify_no("[AUTHENTICATIONFAILED] Invalid credentials (Failure)"),
            BackendError::AuthFailed(_)
        ));
        assert!(matches!(classify_no("[NONEXISTENT] Unknown Mailbox: Foo"), BackendError::NotFound(_)));
        assert!(matches!(classify_no("Mailbox doesn't exist: Foo"), BackendError::NotFound(_)));
        assert!(matches!(classify_no("[NOPERM] denied"), BackendError::PermissionDenied(_)));
        assert!(matches!(classify_no("[OVERQUOTA] full"), BackendError::TooLarge(_)));
        assert!(matches!(classify_no("something odd"), BackendError::Protocol(_)));
    }

    #[test]
    fn outcome_text_is_extracted() {
        let raw = "outcome: ResponseOutcome { code: None, information: Some(\"Invalid credentials\") }";
        assert_eq!(readable_outcome(raw), "Invalid credentials");
        assert_eq!(readable_outcome("plain"), "plain");
        assert!(matches!(classify_no(raw), BackendError::AuthFailed(m) if m == "Invalid credentials"));
    }

    #[test]
    fn login_refusals_are_auth_failures() {
        assert!(matches!(map_login(ImapError::No("denied".into())), BackendError::AuthFailed(_)));
        assert!(matches!(map_login(ImapError::No("[UNAVAILABLE] try later".into())), BackendError::Network(_)));
        assert!(matches!(map_login(ImapError::ConnectionLost), BackendError::Network(_)));
    }

    #[test]
    fn io_timeouts_are_timeouts() {
        let e = std::io::Error::new(std::io::ErrorKind::TimedOut, "slow");
        assert!(matches!(map_io(&e), BackendError::Timeout(_)));
        let e = std::io::Error::new(std::io::ErrorKind::ConnectionRefused, "refused");
        assert!(matches!(map_io(&e), BackendError::Network(_)));
    }

    #[test]
    fn context_keeps_the_kind() {
        let e = with_context(BackendError::AuthFailed("bad".into()), "IMAP");
        assert_eq!(e, BackendError::AuthFailed("IMAP: bad".into()));
    }
}
