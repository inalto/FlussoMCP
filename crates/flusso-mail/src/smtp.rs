//! SMTP transport construction (lettre over rustls).

use std::time::Duration;

use flusso_core::backend::{BackendError, BackendResult};
use flusso_core::models::{MailAccount, MailSecurity};
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::Tls;
use lettre::{AsyncSmtpTransport, Tokio1Executor};

use crate::conn::lettre_tls_parameters;

/// Socket timeout inside lettre (connect, each command).
pub const SMTP_TIMEOUT: Duration = Duration::from_secs(30);

pub type Transport = AsyncSmtpTransport<Tokio1Executor>;

/// Builds a transport for the account (a new connection is opened per message).
pub fn transport(account: &MailAccount, secret: &str) -> BackendResult<Transport> {
    let host = account.smtp_host.trim();
    if host.is_empty() {
        return Err(BackendError::InvalidInput("the SMTP server is not configured".into()));
    }
    let tls = match account.smtp_security {
        MailSecurity::Tls => Tls::Wrapper(lettre_tls_parameters(host)?),
        MailSecurity::Starttls => Tls::Required(lettre_tls_parameters(host)?),
        MailSecurity::None => Tls::None,
    };
    let mut builder = Transport::builder_dangerous(host).port(account.smtp_port).timeout(Some(SMTP_TIMEOUT)).tls(tls);
    let user = account.username.trim();
    if !user.is_empty() && !secret.is_empty() {
        builder = builder.credentials(Credentials::new(user.to_string(), secret.to_string()));
    }
    Ok(builder.build())
}

/// Servers that store a copy of every sent message themselves (an IMAP APPEND would duplicate it).
pub fn server_saves_sent_copy(account: &MailAccount) -> bool {
    let host = account.smtp_host.trim().to_lowercase();
    ["gmail.com", "googlemail.com", "office365.com", "outlook.com"]
        .iter()
        .any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(smtp_host: &str) -> MailAccount {
        let ts = flusso_core::now();
        MailAccount {
            id: "x".into(),
            name: "x".into(),
            email: "a@b.c".into(),
            display_name: None,
            username: "a".into(),
            imap_host: "i".into(),
            imap_port: 993,
            imap_security: MailSecurity::Tls,
            smtp_host: smtp_host.into(),
            smtp_port: 465,
            smtp_security: MailSecurity::Tls,
            secret_ref: None,
            signature: None,
            can_send: true,
            enabled: true,
            last_check_at: None,
            last_check_ok: None,
            last_check_error: None,
            created_at: ts,
            updated_at: ts,
            tag_ids: vec![],
        }
    }

    #[test]
    fn detects_providers_that_keep_a_sent_copy() {
        assert!(server_saves_sent_copy(&account("smtp.gmail.com")));
        assert!(server_saves_sent_copy(&account("smtp.office365.com")));
        assert!(server_saves_sent_copy(&account("smtp-mail.outlook.com")));
        assert!(!server_saves_sent_copy(&account("smtp.example.com")));
        assert!(!server_saves_sent_copy(&account("notgmail.com")));
    }

    #[test]
    fn empty_host_is_rejected() {
        assert!(matches!(transport(&account(" "), "pw"), Err(BackendError::InvalidInput(_))));
    }
}
