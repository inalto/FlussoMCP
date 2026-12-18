//! Mail accounts.

use rusqlite::{Connection, OptionalExtension, Row, params};

use super::tags::{delete_target_tags, load_tag_map, load_target_tags, set_target_tags};
use super::{Store, col_enum, col_ts, col_ts_opt, non_empty, trim_opt, ts_opt_sql};
use crate::error::{CoreError, Result};
use crate::models::{MailAccount, MailAccountInput, ResourceKind, TagTargetKind};
use crate::util::{new_id, now, ts_to_sql};

const COLS: &str = "id, name, email, display_name, username, imap_host, imap_port, imap_security, smtp_host, \
    smtp_port, smtp_security, secret_ref, signature, can_send, enabled, last_check_at, last_check_ok, \
    last_check_error, created_at, updated_at";

fn row_to_account(r: &Row<'_>) -> rusqlite::Result<MailAccount> {
    Ok(MailAccount {
        id: r.get("id")?,
        name: r.get("name")?,
        email: r.get("email")?,
        display_name: r.get("display_name")?,
        username: r.get("username")?,
        imap_host: r.get("imap_host")?,
        imap_port: r.get("imap_port")?,
        imap_security: col_enum(r, "imap_security")?,
        smtp_host: r.get("smtp_host")?,
        smtp_port: r.get("smtp_port")?,
        smtp_security: col_enum(r, "smtp_security")?,
        secret_ref: r.get("secret_ref")?,
        signature: r.get("signature")?,
        can_send: r.get("can_send")?,
        enabled: r.get("enabled")?,
        last_check_at: col_ts_opt(r, "last_check_at")?,
        last_check_ok: r.get("last_check_ok")?,
        last_check_error: r.get("last_check_error")?,
        created_at: col_ts(r, "created_at")?,
        updated_at: col_ts(r, "updated_at")?,
        tag_ids: Vec::new(),
    })
}

/// Validated, trimmed copy of the input.
fn validate(input: &MailAccountInput) -> Result<MailAccountInput> {
    let email = non_empty(&input.email, "email")?;
    if !email.contains('@') {
        return Err(CoreError::InvalidInput("email address is not valid".into()));
    }
    if input.imap_port == 0 || input.smtp_port == 0 {
        return Err(CoreError::InvalidInput("ports must be between 1 and 65535".into()));
    }
    Ok(MailAccountInput {
        name: non_empty(&input.name, "name")?,
        email,
        display_name: trim_opt(&input.display_name),
        username: non_empty(&input.username, "username")?,
        imap_host: non_empty(&input.imap_host, "IMAP host")?,
        imap_port: input.imap_port,
        imap_security: input.imap_security,
        smtp_host: non_empty(&input.smtp_host, "SMTP host")?,
        smtp_port: input.smtp_port,
        smtp_security: input.smtp_security,
        signature: input.signature.clone().filter(|s| !s.trim().is_empty()),
        can_send: input.can_send,
        enabled: input.enabled,
        tag_ids: input.tag_ids.clone(),
    })
}

pub(crate) fn insert_account(c: &Connection, a: &MailAccount) -> Result<()> {
    c.execute(
        &format!("INSERT INTO mail_accounts({COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20)"),
        params![
            a.id, a.name, a.email, a.display_name, a.username, a.imap_host, a.imap_port,
            a.imap_security.as_str(), a.smtp_host, a.smtp_port, a.smtp_security.as_str(), a.secret_ref,
            a.signature, a.can_send, a.enabled, ts_opt_sql(&a.last_check_at), a.last_check_ok,
            a.last_check_error, ts_to_sql(&a.created_at), ts_to_sql(&a.updated_at)
        ],
    )
    .map_err(|e| super::map_constraint(e, "mail account"))?;
    Ok(())
}

pub(crate) fn get_conn(c: &Connection, id: &str) -> Result<MailAccount> {
    let mut a = c
        .query_row(&format!("SELECT {COLS} FROM mail_accounts WHERE id = ?1"), [id], row_to_account)
        .optional()?
        .ok_or_else(|| CoreError::not_found("mail account", id))?;
    a.tag_ids = load_target_tags(c, TagTargetKind::MailAccount, id)?;
    Ok(a)
}

/// Removes rules scoped to a deleted resource.
pub(crate) fn delete_resource_rules(c: &Connection, kind: ResourceKind, id: &str) -> Result<()> {
    c.execute("DELETE FROM auto_rules WHERE resource_kind = ?1 AND resource_id = ?2", params![kind.as_str(), id])?;
    Ok(())
}

impl Store {
    /// All accounts by name.
    pub fn list_mail_accounts(&self) -> Result<Vec<MailAccount>> {
        self.with_conn(|c| {
            let tags = load_tag_map(c, TagTargetKind::MailAccount)?;
            let mut st =
                c.prepare(&format!("SELECT {COLS} FROM mail_accounts ORDER BY name COLLATE NOCASE, created_at"))?;
            let mut out = st.query_map([], row_to_account)?.collect::<rusqlite::Result<Vec<_>>>()?;
            for a in &mut out {
                a.tag_ids = tags.get(&a.id).cloned().unwrap_or_default();
            }
            Ok(out)
        })
    }

    pub fn get_mail_account(&self, id: &str) -> Result<MailAccount> {
        self.with_conn(|c| get_conn(c, id))
    }

    /// Creates an account (without password: set it with the vault, then
    /// [`Store::set_mail_account_secret_ref`]).
    pub fn create_mail_account(&self, input: &MailAccountInput) -> Result<MailAccount> {
        let v = validate(input)?;
        let ts = now();
        let a = MailAccount {
            id: new_id(),
            name: v.name,
            email: v.email,
            display_name: v.display_name,
            username: v.username,
            imap_host: v.imap_host,
            imap_port: v.imap_port,
            imap_security: v.imap_security,
            smtp_host: v.smtp_host,
            smtp_port: v.smtp_port,
            smtp_security: v.smtp_security,
            secret_ref: None,
            signature: v.signature,
            can_send: v.can_send,
            enabled: v.enabled,
            last_check_at: None,
            last_check_ok: None,
            last_check_error: None,
            created_at: ts,
            updated_at: ts,
            tag_ids: Vec::new(),
        };
        self.with_tx(|tx| {
            insert_account(tx, &a)?;
            if let Some(tags) = &v.tag_ids {
                set_target_tags(tx, TagTargetKind::MailAccount, &a.id, tags)?;
            }
            get_conn(tx, &a.id)
        })
    }

    /// Full update of the editable fields (secret ref and check status untouched).
    pub fn update_mail_account(&self, id: &str, input: &MailAccountInput) -> Result<MailAccount> {
        let v = validate(input)?;
        self.with_tx(|tx| {
            let n = tx.execute(
                "UPDATE mail_accounts SET name=?2, email=?3, display_name=?4, username=?5, imap_host=?6,
                 imap_port=?7, imap_security=?8, smtp_host=?9, smtp_port=?10, smtp_security=?11,
                 signature=?12, can_send=?13, enabled=?14, updated_at=?15 WHERE id=?1",
                params![
                    id,
                    v.name,
                    v.email,
                    v.display_name,
                    v.username,
                    v.imap_host,
                    v.imap_port,
                    v.imap_security.as_str(),
                    v.smtp_host,
                    v.smtp_port,
                    v.smtp_security.as_str(),
                    v.signature,
                    v.can_send,
                    v.enabled,
                    ts_to_sql(&now())
                ],
            )?;
            if n == 0 {
                return Err(CoreError::not_found("mail account", id));
            }
            if let Some(tags) = &v.tag_ids {
                set_target_tags(tx, TagTargetKind::MailAccount, id, tags)?;
            }
            get_conn(tx, id)
        })
    }

    pub fn set_mail_account_enabled(&self, id: &str, enabled: bool) -> Result<MailAccount> {
        self.with_tx(|tx| {
            let n = tx.execute(
                "UPDATE mail_accounts SET enabled=?2, updated_at=?3 WHERE id=?1",
                params![id, enabled, ts_to_sql(&now())],
            )?;
            if n == 0 {
                return Err(CoreError::not_found("mail account", id));
            }
            get_conn(tx, id)
        })
    }

    /// Records the vault reference of the password (`None` = no password).
    pub fn set_mail_account_secret_ref(&self, id: &str, secret_ref: Option<&str>) -> Result<()> {
        let n = self.with_conn(|c| {
            Ok(c.execute(
                "UPDATE mail_accounts SET secret_ref=?2, updated_at=?3 WHERE id=?1",
                params![id, secret_ref, ts_to_sql(&now())],
            )?)
        })?;
        if n == 0 {
            return Err(CoreError::not_found("mail account", id));
        }
        Ok(())
    }

    /// Stores the outcome of a connection test.
    pub fn record_mail_account_check(&self, id: &str, ok: bool, error: Option<&str>) -> Result<()> {
        self.with_conn(|c| {
            c.execute(
                "UPDATE mail_accounts SET last_check_at=?2, last_check_ok=?3, last_check_error=?4 WHERE id=?1",
                params![id, ts_to_sql(&now()), ok, error],
            )?;
            Ok(())
        })
    }

    /// Deletes the account, its tags, its stored secret and the auto rules scoped to it.
    pub fn delete_mail_account(&self, id: &str) -> Result<()> {
        self.with_tx(|tx| {
            let a = get_conn(tx, id)?;
            tx.execute("DELETE FROM mail_accounts WHERE id = ?1", [id])?;
            delete_target_tags(tx, TagTargetKind::MailAccount, id)?;
            delete_resource_rules(tx, ResourceKind::MailAccount, id)?;
            if let Some(r) = a.secret_ref {
                tx.execute("DELETE FROM secrets WHERE ref = ?1", [r])?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::models::{MailSecurity, TAG_EMAIL_ID};
    use crate::store::test_util::store;

    pub fn sample_input(name: &str) -> MailAccountInput {
        MailAccountInput {
            name: name.into(),
            email: "mario@example.com".into(),
            display_name: Some("Mario Rossi".into()),
            username: "mario@example.com".into(),
            imap_host: "imap.example.com".into(),
            imap_port: 993,
            imap_security: MailSecurity::Tls,
            smtp_host: "smtp.example.com".into(),
            smtp_port: 587,
            smtp_security: MailSecurity::Starttls,
            signature: None,
            can_send: true,
            enabled: true,
            tag_ids: Some(vec![TAG_EMAIL_ID.into()]),
        }
    }

    #[test]
    fn crud_round_trip() {
        let s = store();
        let a = s.create_mail_account(&sample_input("Lavoro")).unwrap();
        assert_eq!(a.tag_ids, vec![TAG_EMAIL_ID]);
        assert_eq!(s.get_mail_account(&a.id).unwrap(), a);

        let mut inp = sample_input("Personale");
        inp.tag_ids = None;
        inp.imap_security = MailSecurity::Starttls;
        let b = s.update_mail_account(&a.id, &inp).unwrap();
        assert_eq!(b.name, "Personale");
        assert_eq!(b.imap_security, MailSecurity::Starttls);
        assert_eq!(b.tag_ids, vec![TAG_EMAIL_ID], "tags untouched when tag_ids is None");

        s.set_mail_account_secret_ref(&a.id, Some("mail:x")).unwrap();
        s.record_mail_account_check(&a.id, false, Some("auth failed")).unwrap();
        let c = s.get_mail_account(&a.id).unwrap();
        assert_eq!(c.secret_ref.as_deref(), Some("mail:x"));
        assert_eq!(c.last_check_ok, Some(false));
        assert!(!s.set_mail_account_enabled(&a.id, false).unwrap().enabled);
        assert_eq!(s.list_mail_accounts().unwrap().len(), 1);

        let mut bad = sample_input("x");
        bad.email = "nope".into();
        assert!(matches!(s.create_mail_account(&bad), Err(CoreError::InvalidInput(_))));

        s.put_secret_raw("mail:x", b"n", b"c").unwrap();
        s.delete_mail_account(&a.id).unwrap();
        assert!(s.get_secret_raw("mail:x").unwrap().is_none());
        assert!(s.tags_for_target(TagTargetKind::MailAccount, &a.id).unwrap().is_empty());
        assert!(matches!(s.get_mail_account(&a.id), Err(CoreError::NotFound { .. })));
    }
}
