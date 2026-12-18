//! API keys: `flusso_` + 40 base62 characters. Only the SHA-256 (hex) and the first
//! 12 characters (`prefix`) are stored; the plaintext is returned once at creation.

use rand::RngExt as _;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use super::{Store, col_json, col_ts, col_ts_opt, map_constraint, non_empty, trim_opt, ts_opt_sql};
use crate::error::{AuthFailure, CoreError, Result};
use crate::models::{ApiKey, ApiKeyInput, CreatedApiKey};
use crate::util::{Timestamp, new_id, now, ts_to_sql};

/// Note stored on the pending actions of a revoked or deleted key.
const KEY_GONE_NOTE: &str = "Annullata: la chiave API che l'ha chiesta è stata revocata o eliminata";

/// Every key starts with this.
pub const API_KEY_PREFIX: &str = "flusso_";
const RANDOM_LEN: usize = 40;
const PREFIX_LEN: usize = 12;
const BASE62: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

const COLS: &str = "id, name, prefix, hash, scopes, note, expires_at, last_used_at, revoked_at, created_at";

/// An API key with its hash, as stored (exports only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiKeyRecord {
    #[serde(flatten)]
    pub key: ApiKey,
    /// Lowercase hex SHA-256 of the full key.
    pub hash: String,
}

/// Lowercase hex SHA-256 of a key.
pub fn hash_api_key(plaintext: &str) -> String {
    hex::encode(Sha256::digest(plaintext.as_bytes()))
}

fn generate_plaintext() -> String {
    let mut rng = rand::rng();
    let mut s = String::with_capacity(API_KEY_PREFIX.len() + RANDOM_LEN);
    s.push_str(API_KEY_PREFIX);
    for _ in 0..RANDOM_LEN {
        s.push(BASE62[rng.random_range(0..BASE62.len())] as char);
    }
    s
}

fn is_well_formed(k: &str) -> bool {
    k.len() == API_KEY_PREFIX.len() + RANDOM_LEN
        && k.starts_with(API_KEY_PREFIX)
        && k[API_KEY_PREFIX.len()..].bytes().all(|b| b.is_ascii_alphanumeric())
}

fn row_to_record(r: &Row<'_>) -> rusqlite::Result<ApiKeyRecord> {
    Ok(ApiKeyRecord {
        key: ApiKey {
            id: r.get("id")?,
            name: r.get("name")?,
            prefix: r.get("prefix")?,
            scopes: col_json(r, "scopes")?,
            note: r.get("note")?,
            expires_at: col_ts_opt(r, "expires_at")?,
            last_used_at: col_ts_opt(r, "last_used_at")?,
            revoked_at: col_ts_opt(r, "revoked_at")?,
            created_at: col_ts(r, "created_at")?,
        },
        hash: r.get("hash")?,
    })
}

pub(crate) fn insert_record(c: &Connection, rec: &ApiKeyRecord) -> Result<()> {
    let k = &rec.key;
    c.execute(
        &format!("INSERT INTO api_keys({COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)"),
        params![
            k.id,
            k.name,
            k.prefix,
            rec.hash,
            serde_json::to_string(&k.scopes)?,
            k.note,
            ts_opt_sql(&k.expires_at),
            ts_opt_sql(&k.last_used_at),
            ts_opt_sql(&k.revoked_at),
            ts_to_sql(&k.created_at)
        ],
    )
    .map_err(|e| map_constraint(e, "API key"))?;
    Ok(())
}

fn get_record(c: &Connection, id: &str) -> Result<ApiKeyRecord> {
    c.query_row(&format!("SELECT {COLS} FROM api_keys WHERE id = ?1"), [id], row_to_record)
        .optional()?
        .ok_or_else(|| CoreError::not_found("API key", id))
}

impl Store {
    /// Creates a key; the returned `plaintext` is the only time the full key is available.
    pub fn create_api_key(&self, input: &ApiKeyInput) -> Result<CreatedApiKey> {
        let name = non_empty(&input.name, "key name")?;
        let plaintext = generate_plaintext();
        let rec = ApiKeyRecord {
            key: ApiKey {
                id: new_id(),
                name,
                prefix: plaintext[..PREFIX_LEN].to_owned(),
                scopes: input.scopes.clone(),
                note: trim_opt(&input.note),
                expires_at: input.expires_at,
                last_used_at: None,
                revoked_at: None,
                created_at: now(),
            },
            hash: hash_api_key(&plaintext),
        };
        self.with_conn(|c| insert_record(c, &rec))?;
        Ok(CreatedApiKey { key: rec.key, plaintext })
    }

    /// All keys, newest first.
    pub fn list_api_keys(&self) -> Result<Vec<ApiKey>> {
        Ok(self.list_api_key_records()?.into_iter().map(|r| r.key).collect())
    }

    /// All keys with hashes (export).
    pub fn list_api_key_records(&self) -> Result<Vec<ApiKeyRecord>> {
        self.with_conn(|c| {
            let mut st = c.prepare(&format!("SELECT {COLS} FROM api_keys ORDER BY created_at DESC"))?;
            Ok(st.query_map([], row_to_record)?.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    pub fn get_api_key(&self, id: &str) -> Result<ApiKey> {
        self.with_conn(|c| get_record(c, id).map(|r| r.key))
    }

    /// Updates name, scopes, note and expiry.
    pub fn update_api_key(&self, id: &str, input: &ApiKeyInput) -> Result<ApiKey> {
        let name = non_empty(&input.name, "key name")?;
        self.with_tx(|tx| {
            let n = tx.execute(
                "UPDATE api_keys SET name=?2, scopes=?3, note=?4, expires_at=?5 WHERE id=?1",
                params![
                    id,
                    name,
                    serde_json::to_string(&input.scopes)?,
                    trim_opt(&input.note),
                    ts_opt_sql(&input.expires_at)
                ],
            )?;
            if n == 0 {
                return Err(CoreError::not_found("API key", id));
            }
            get_record(tx, id).map(|r| r.key)
        })
    }

    /// Revokes a key (idempotent: keeps the first revocation time). Its pending actions are
    /// cancelled, so nothing it queued can still be approved.
    pub fn revoke_api_key(&self, id: &str) -> Result<ApiKey> {
        self.with_tx(|tx| {
            get_record(tx, id)?;
            tx.execute(
                "UPDATE api_keys SET revoked_at = COALESCE(revoked_at, ?2) WHERE id = ?1",
                params![id, ts_to_sql(&now())],
            )?;
            super::cancel_pending_of_key(tx, id, KEY_GONE_NOTE)?;
            get_record(tx, id).map(|r| r.key)
        })
    }

    /// Deletes a key and the auto rules restricted to it; its pending actions are cancelled.
    /// Its actions/activity stay in history.
    pub fn delete_api_key(&self, id: &str) -> Result<()> {
        self.with_tx(|tx| {
            if tx.execute("DELETE FROM api_keys WHERE id = ?1", [id])? == 0 {
                return Err(CoreError::not_found("API key", id));
            }
            tx.execute("DELETE FROM auto_rules WHERE api_key_id = ?1", [id])?;
            super::cancel_pending_of_key(tx, id, KEY_GONE_NOTE)?;
            Ok(())
        })
    }

    /// Verifies a bearer key with a constant-time hash comparison, rejecting revoked and
    /// expired keys, and records `last_used_at`. Errors are `CoreError::Auth(_)`.
    pub fn verify_api_key(&self, plaintext: &str) -> Result<ApiKey> {
        self.verify_api_key_at(plaintext, now())
    }

    /// Same as [`Store::verify_api_key`] with an explicit clock (tests).
    pub fn verify_api_key_at(&self, plaintext: &str, at: Timestamp) -> Result<ApiKey> {
        let plaintext = plaintext.trim();
        if !is_well_formed(plaintext) {
            return Err(CoreError::Auth(AuthFailure::Malformed));
        }
        let hash = hash_api_key(plaintext);
        self.with_conn(|c| {
            let mut st = c.prepare_cached(&format!("SELECT {COLS} FROM api_keys WHERE prefix = ?1"))?;
            let candidates =
                st.query_map([&plaintext[..PREFIX_LEN]], row_to_record)?.collect::<rusqlite::Result<Vec<_>>>()?;
            let mut found: Option<ApiKeyRecord> = None;
            for rec in candidates {
                // Constant-time on the hash bytes; hashes always have equal length.
                if bool::from(rec.hash.as_bytes().ct_eq(hash.as_bytes())) {
                    found = Some(rec);
                }
            }
            let rec = found.ok_or(CoreError::Auth(AuthFailure::Unknown))?;
            if rec.key.revoked_at.is_some() {
                return Err(CoreError::Auth(AuthFailure::Revoked));
            }
            if rec.key.expires_at.is_some_and(|e| e <= at) {
                return Err(CoreError::Auth(AuthFailure::Expired));
            }
            c.execute("UPDATE api_keys SET last_used_at = ?2 WHERE id = ?1", params![rec.key.id, ts_to_sql(&at)])?;
            let mut key = rec.key;
            key.last_used_at = Some(at);
            Ok(key)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ApiKeyScopes, KeyApproval, Selector};
    use crate::store::test_util::store;

    fn input(name: &str) -> ApiKeyInput {
        ApiKeyInput { name: name.into(), scopes: ApiKeyScopes::default(), note: None, expires_at: None }
    }

    #[test]
    fn create_and_verify() {
        let s = store();
        let created = s.create_api_key(&input("Claude Desktop")).unwrap();
        assert!(is_well_formed(&created.plaintext));
        assert_eq!(created.key.prefix, &created.plaintext[..12]);
        assert!(created.key.prefix.starts_with("flusso_"));
        // only the hash is stored
        let rec = &s.list_api_key_records().unwrap()[0];
        assert_eq!(rec.hash, hash_api_key(&created.plaintext));
        assert!(!rec.hash.contains(&created.plaintext[7..]));

        let k = s.verify_api_key(&created.plaintext).unwrap();
        assert_eq!(k.id, created.key.id);
        assert!(s.get_api_key(&k.id).unwrap().last_used_at.is_some());

        assert!(matches!(s.verify_api_key("nope"), Err(CoreError::Auth(AuthFailure::Malformed))));
        let mut wrong = created.plaintext.clone();
        wrong.pop();
        wrong.push(if created.plaintext.ends_with('a') { 'b' } else { 'a' });
        assert!(matches!(s.verify_api_key(&wrong), Err(CoreError::Auth(AuthFailure::Unknown))));

        s.revoke_api_key(&k.id).unwrap();
        assert!(matches!(s.verify_api_key(&created.plaintext), Err(CoreError::Auth(AuthFailure::Revoked))));
    }

    #[test]
    fn expiry_update_delete() {
        let s = store();
        let t = now();
        let mut inp = input("Temp");
        inp.expires_at = Some(t + chrono::Duration::hours(1));
        let c = s.create_api_key(&inp).unwrap();
        assert!(s.verify_api_key_at(&c.plaintext, t).is_ok());
        assert!(matches!(
            s.verify_api_key_at(&c.plaintext, t + chrono::Duration::hours(2)),
            Err(CoreError::Auth(AuthFailure::Expired))
        ));

        let mut upd = input("Renamed");
        upd.scopes = ApiKeyScopes {
            tools: Selector::Only(vec!["mail_send".into()]),
            mail_accounts: Selector::None,
            folders: Selector::Tags(vec!["t".into()]),
            allow_execute: true,
            approval: KeyApproval::AlwaysAsk,
            telegram: Default::default(),
        };
        let k = s.update_api_key(&c.key.id, &upd).unwrap();
        assert_eq!(k.name, "Renamed");
        assert_eq!(k.scopes, upd.scopes);
        assert_eq!(k.expires_at, None);
        assert!(s.verify_api_key_at(&c.plaintext, t + chrono::Duration::hours(2)).is_ok());

        s.delete_api_key(&k.id).unwrap();
        assert!(matches!(s.get_api_key(&k.id), Err(CoreError::NotFound { .. })));
        assert!(s.delete_api_key(&k.id).is_err());
    }

    #[test]
    fn revoking_or_deleting_a_key_cancels_its_pending_actions() {
        use crate::models::ActionStatus;
        use crate::store::actions::tests::new_action;
        let s = store();
        let k = s.create_api_key(&input("Leaked")).unwrap().key;
        let other = s.create_api_key(&input("Other")).unwrap().key;
        let with_key = |id: &str| {
            let mut a = new_action("files_delete");
            a.api_key_id = Some(id.to_owned());
            a
        };
        let mine = s.insert_action(&with_key(&k.id)).unwrap();
        let theirs = s.insert_action(&with_key(&other.id)).unwrap();
        let mut done = with_key(&k.id);
        done.decision = Some(crate::models::DecidedBy::User);
        let approved = s.insert_action(&done).unwrap();

        s.revoke_api_key(&k.id).unwrap();
        let a = s.get_action(&mine.id).unwrap();
        assert_eq!(a.status, ActionStatus::Cancelled);
        assert_eq!(a.decided_by, Some(crate::models::DecidedBy::System));
        assert!(!s.approve_action(&mine.id, &crate::models::Decider::user(), None).unwrap());
        assert_eq!(s.get_action(&theirs.id).unwrap().status, ActionStatus::Pending);
        assert_eq!(s.get_action(&approved.id).unwrap().status, ActionStatus::Approved, "only pending ones");

        s.delete_api_key(&other.id).unwrap();
        assert_eq!(s.get_action(&theirs.id).unwrap().status, ActionStatus::Cancelled);
    }
}
