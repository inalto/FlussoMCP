//! Secret vault: XChaCha20-Poly1305 encrypted rows in the `secrets` table.
//!
//! Each secret gets a fresh random 24-byte nonce; the secret reference is bound as associated
//! data, so a ciphertext copied under another reference does not decrypt.
//!
//! # Master key
//!
//! [`SecretVault::open`] looks for the 32-byte master key, in order:
//! 1. the OS keychain (`keyring` crate: Windows Credential Manager, macOS Keychain, Secret
//!    Service on Linux via pure-Rust `zbus`), service `FlussoMCP`, one entry per data dir;
//! 2. the `master.key` file in the data dir (base64, permissions 0600 on Unix; on Windows the
//!    per-user profile ACL protects it).
//!
//! If none exists and the database holds no secrets, a key is generated and stored in the
//! keychain (verified by reading it back) or, if the keychain is unavailable (headless Linux
//! without a Secret Service daemon, CI), in the file. Set `FLUSSO_VAULT_FILE_ONLY=1` to skip
//! the keychain entirely (portable installs, integration tests).
//!
//! A canary secret detects a wrong key: opening never silently replaces a key that
//! encrypted existing secrets. [`SecretVault::reset_master_key`] is the explicit recovery path.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use zeroize::{Zeroize, Zeroizing};

use crate::backend::{BackendError, SecretSink};
use crate::error::{CoreError, Result};
use crate::models::MasterKeySource;
use crate::paths::DataPaths;
use crate::store::Store;

/// Reference of the canary secret (never exported).
pub const CANARY_REF: &str = "__vault_canary__";
/// Environment variable: when set to `1`/`true`, the OS keychain is never used.
pub const VAULT_FILE_ONLY_ENV: &str = "FLUSSO_VAULT_FILE_ONLY";
const KEYRING_SERVICE: &str = "FlussoMCP";
const CANARY_VALUE: &str = "flusso-vault-ok";
const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 24;

/// Encrypted form of one secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedSecret {
    pub nonce: Vec<u8>,
    pub ciphertext: Vec<u8>,
}

/// Cheaply cloneable vault bound to a [`Store`].
#[derive(Clone)]
pub struct SecretVault {
    store: Store,
    cipher: Arc<XChaCha20Poly1305>,
    source: MasterKeySource,
}

impl std::fmt::Debug for SecretVault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SecretVault").field("source", &self.source).finish_non_exhaustive()
    }
}

fn file_only() -> bool {
    std::env::var(VAULT_FILE_ONLY_ENV).is_ok_and(|v| matches!(v.trim(), "1" | "true" | "yes"))
}

/// One keychain entry per data directory, so test/portable data dirs never share keys.
fn keyring_account(paths: &DataPaths) -> String {
    use sha2::Digest as _;
    let root = std::fs::canonicalize(&paths.root).unwrap_or_else(|_| paths.root.clone());
    let digest = sha2::Sha256::digest(root.to_string_lossy().as_bytes());
    format!("master-key-{}", &hex::encode(digest)[..16])
}

fn decode_key(text: &str) -> Result<Zeroizing<[u8; KEY_LEN]>> {
    let mut bytes = Zeroizing::new(crate::util::b64_decode(text.trim())?);
    if bytes.len() != KEY_LEN {
        return Err(CoreError::MasterKey("stored master key has the wrong length".into()));
    }
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    key.copy_from_slice(&bytes);
    bytes.zeroize();
    Ok(key)
}

fn keychain_get(account: &str) -> Option<Zeroizing<[u8; KEY_LEN]>> {
    let entry = match keyring::Entry::new(KEYRING_SERVICE, account) {
        Ok(e) => e,
        Err(e) => {
            tracing::debug!(error = %e, "OS keychain unavailable");
            return None;
        }
    };
    match entry.get_password() {
        Ok(text) => {
            let text = Zeroizing::new(text);
            match decode_key(&text) {
                Ok(k) => Some(k),
                Err(e) => {
                    tracing::warn!(error = %e, "ignoring invalid master key in the OS keychain");
                    None
                }
            }
        }
        Err(keyring::Error::NoEntry) => None,
        Err(e) => {
            tracing::debug!(error = %e, "cannot read the OS keychain");
            None
        }
    }
}

/// Stores the key and reads it back; `true` only if the round trip worked.
fn keychain_set(account: &str, key: &[u8; KEY_LEN]) -> bool {
    let encoded = Zeroizing::new(crate::util::b64_encode(key));
    let stored = keyring::Entry::new(KEYRING_SERVICE, account).and_then(|e| e.set_password(&encoded));
    if let Err(e) = stored {
        tracing::info!(error = %e, "OS keychain not usable, falling back to master.key file");
        return false;
    }
    keychain_get(account).is_some_and(|k| *k == *key)
}

fn keychain_delete(account: &str) {
    if let Ok(e) = keyring::Entry::new(KEYRING_SERVICE, account) {
        let _ = e.delete_credential();
    }
}

fn read_key_file(path: &Path) -> Result<Option<Zeroizing<[u8; KEY_LEN]>>> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let text = Zeroizing::new(text);
            decode_key(&text).map(Some)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(CoreError::MasterKey(format!("cannot read {}: {e}", path.display()))),
    }
}

fn write_key_file(path: &Path, key: &[u8; KEY_LEN]) -> Result<()> {
    use std::io::Write as _;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    let mut f = opts.open(path).map_err(|e| CoreError::MasterKey(format!("cannot create {}: {e}", path.display())))?;
    let encoded = Zeroizing::new(crate::util::b64_encode(key));
    f.write_all(encoded.as_bytes())?;
    f.sync_all()?;
    Ok(())
}

fn random_key() -> Zeroizing<[u8; KEY_LEN]> {
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    rand::fill(&mut key[..]);
    key
}

impl SecretVault {
    /// Opens the vault for a data directory (see module docs for the key lookup order).
    pub fn open(store: Store, paths: &DataPaths) -> Result<Self> {
        Self::open_inner(store, paths, file_only())
    }

    /// Like [`SecretVault::open`] but never uses the OS keychain (`master.key` file only).
    /// Handy for integration tests on a temporary data dir.
    pub fn open_file_only(store: Store, paths: &DataPaths) -> Result<Self> {
        Self::open_inner(store, paths, true)
    }

    fn open_inner(store: Store, paths: &DataPaths, file_only: bool) -> Result<Self> {
        let account = keyring_account(paths);
        let key_file = paths.master_key_path();

        let (key, source) = if let Some(k) = (!file_only).then(|| keychain_get(&account)).flatten() {
            (k, MasterKeySource::Keychain)
        } else if let Some(k) = read_key_file(&key_file)? {
            (k, MasterKeySource::File)
        } else {
            if !store.list_secret_refs()?.is_empty() {
                return Err(CoreError::MasterKey(
                    "the master key is missing but the database contains encrypted secrets; \
                     restore the key or reset the vault (stored passwords will be lost)"
                        .into(),
                ));
            }
            let key = random_key();
            if !file_only && keychain_set(&account, &key) {
                (key, MasterKeySource::Keychain)
            } else {
                write_key_file(&key_file, &key)?;
                (key, MasterKeySource::File)
            }
        };
        let vault = Self::from_key(store, &key, source)?;
        vault.check_canary()?;
        tracing::info!(source = ?source, "secret vault opened");
        Ok(vault)
    }

    /// Vault with an explicit key (tests, tools). Does not touch the keychain or files.
    pub fn with_key(store: Store, key: [u8; KEY_LEN]) -> Result<Self> {
        let key = Zeroizing::new(key);
        let vault = Self::from_key(store, &key, MasterKeySource::Provided)?;
        vault.check_canary()?;
        Ok(vault)
    }

    fn from_key(store: Store, key: &[u8; KEY_LEN], source: MasterKeySource) -> Result<Self> {
        let cipher = XChaCha20Poly1305::new_from_slice(key).map_err(|e| CoreError::Crypto(e.to_string()))?;
        Ok(Self { store, cipher: Arc::new(cipher), source })
    }

    fn check_canary(&self) -> Result<()> {
        match self.store.get_secret_raw(CANARY_REF)? {
            Some((nonce, ciphertext)) => {
                let plain = self
                    .unseal(CANARY_REF, &SealedSecret { nonce, ciphertext })
                    .map_err(|_| CoreError::MasterKey("the master key does not match the stored secrets".into()))?;
                if plain.as_str() != CANARY_VALUE {
                    return Err(CoreError::MasterKey("vault canary mismatch".into()));
                }
                Ok(())
            }
            None => {
                let sealed = self.seal(CANARY_REF, CANARY_VALUE)?;
                self.store.put_secret_raw(CANARY_REF, &sealed.nonce, &sealed.ciphertext)
            }
        }
    }

    /// Deletes every secret and the master key, then opens a fresh vault. Stored passwords
    /// are lost: accounts and folders keep their configuration but their `secret_ref` is cleared.
    pub fn reset_master_key(store: Store, paths: &DataPaths) -> Result<Self> {
        Self::reset_inner(store, paths, file_only())
    }

    fn reset_inner(store: Store, paths: &DataPaths, file_only: bool) -> Result<Self> {
        store.with_tx(|tx| {
            tx.execute("DELETE FROM secrets", [])?;
            tx.execute("UPDATE mail_accounts SET secret_ref = NULL", [])?;
            tx.execute("UPDATE folders SET secret_ref = NULL", [])?;
            Ok(())
        })?;
        if !file_only {
            keychain_delete(&keyring_account(paths));
        }
        match std::fs::remove_file(paths.master_key_path()) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        Self::open_inner(store, paths, file_only)
    }

    /// Where the master key lives.
    pub fn source(&self) -> MasterKeySource {
        self.source
    }

    /// The store this vault writes to.
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// Encrypts `plaintext` for `secret_ref` (does not store it).
    pub fn seal(&self, secret_ref: &str, plaintext: &str) -> Result<SealedSecret> {
        let mut nonce = [0u8; NONCE_LEN];
        rand::fill(&mut nonce[..]);
        let xnonce = XNonce::from(nonce);
        let ciphertext = self
            .cipher
            .encrypt(&xnonce, Payload { msg: plaintext.as_bytes(), aad: secret_ref.as_bytes() })
            .map_err(|_| CoreError::Crypto("encryption failed".into()))?;
        Ok(SealedSecret { nonce: nonce.to_vec(), ciphertext })
    }

    /// Decrypts a sealed secret of `secret_ref`.
    pub fn unseal(&self, secret_ref: &str, sealed: &SealedSecret) -> Result<Zeroizing<String>> {
        let nonce =
            XNonce::try_from(sealed.nonce.as_slice()).map_err(|_| CoreError::Crypto("invalid nonce length".into()))?;
        let plain = Zeroizing::new(
            self.cipher
                .decrypt(&nonce, Payload { msg: &sealed.ciphertext, aad: secret_ref.as_bytes() })
                .map_err(|_| CoreError::Crypto(format!("cannot decrypt secret '{secret_ref}'")))?,
        );
        let text = std::str::from_utf8(&plain).map_err(|_| CoreError::Crypto("secret is not UTF-8".into()))?;
        Ok(Zeroizing::new(text.to_owned()))
    }

    fn check_ref(secret_ref: &str) -> Result<()> {
        if secret_ref.trim().is_empty() || secret_ref == CANARY_REF {
            return Err(CoreError::InvalidInput("invalid secret reference".into()));
        }
        Ok(())
    }

    /// Encrypts and stores (insert or replace).
    pub fn put(&self, secret_ref: &str, value: &str) -> Result<()> {
        Self::check_ref(secret_ref)?;
        let sealed = self.seal(secret_ref, value)?;
        self.store.put_secret_raw(secret_ref, &sealed.nonce, &sealed.ciphertext)
    }

    /// Decrypted value, `None` if absent.
    pub fn get(&self, secret_ref: &str) -> Result<Option<Zeroizing<String>>> {
        Self::check_ref(secret_ref)?;
        match self.store.get_secret_raw(secret_ref)? {
            Some((nonce, ciphertext)) => self.unseal(secret_ref, &SealedSecret { nonce, ciphertext }).map(Some),
            None => Ok(None),
        }
    }

    /// Returns whether a secret was deleted.
    pub fn delete(&self, secret_ref: &str) -> Result<bool> {
        Self::check_ref(secret_ref)?;
        self.store.delete_secret_raw(secret_ref)
    }

    pub fn contains(&self, secret_ref: &str) -> Result<bool> {
        Ok(self.store.get_secret_raw(secret_ref)?.is_some())
    }

    /// All user secrets decrypted (export with passphrase only). Excludes the canary.
    pub(crate) fn decrypt_all(&self) -> Result<BTreeMap<String, Zeroizing<String>>> {
        let mut out = BTreeMap::new();
        for r in self.store.list_secret_refs()? {
            if r == CANARY_REF {
                continue;
            }
            if let Some(v) = self.get(&r)? {
                out.insert(r, v);
            }
        }
        Ok(out)
    }

    /// A [`SecretSink`] that persists refreshed credentials under `secret_ref`.
    pub fn sink(&self, secret_ref: impl Into<String>) -> VaultSecretSink {
        VaultSecretSink { vault: self.clone(), secret_ref: secret_ref.into() }
    }
}

/// [`SecretSink`] writing into the vault (pass it in `StorageCtx::secret_sink`).
#[derive(Debug, Clone)]
pub struct VaultSecretSink {
    vault: SecretVault,
    secret_ref: String,
}

impl SecretSink for VaultSecretSink {
    fn update_secret(&self, new_secret: &str) -> Result<(), BackendError> {
        self.vault
            .put(&self.secret_ref, new_secret)
            .map_err(|e| BackendError::Secret(format!("cannot save refreshed credential: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::test_util::store;

    #[test]
    fn round_trip_and_aad() {
        let s = store();
        let v = SecretVault::with_key(s.clone(), [7u8; 32]).unwrap();
        v.put("mail:a", "pässwörd").unwrap();
        assert_eq!(v.get("mail:a").unwrap().unwrap().as_str(), "pässwörd");
        assert!(v.contains("mail:a").unwrap());
        assert!(v.get("mail:b").unwrap().is_none());

        // ciphertext is not plaintext and nonces differ per write
        let (n1, c1) = s.get_secret_raw("mail:a").unwrap().unwrap();
        assert!(!c1.windows(4).any(|w| w == b"p\xc3\xa4s"));
        v.put("mail:a", "pässwörd").unwrap();
        let (n2, _) = s.get_secret_raw("mail:a").unwrap().unwrap();
        assert_ne!(n1, n2);

        // moving a ciphertext under another ref fails (AAD binding)
        s.put_secret_raw("mail:b", &n1, &c1).unwrap();
        assert!(v.get("mail:b").is_err());
        s.delete_secret_raw("mail:b").unwrap();

        assert!(v.put(CANARY_REF, "x").is_err());
        assert!(v.delete("mail:a").unwrap());
        assert!(!v.delete("mail:a").unwrap());

        let sink = v.sink("folder:x");
        sink.update_secret("{\"token\":1}").unwrap();
        assert_eq!(v.get("folder:x").unwrap().unwrap().as_str(), "{\"token\":1}");
        assert!(!v.decrypt_all().unwrap().contains_key(CANARY_REF));
    }

    #[test]
    fn wrong_key_is_detected() {
        let s = store();
        SecretVault::with_key(s.clone(), [1u8; 32]).unwrap().put("x", "y").unwrap();
        assert!(matches!(SecretVault::with_key(s.clone(), [2u8; 32]), Err(CoreError::MasterKey(_))));
        assert!(SecretVault::with_key(s, [1u8; 32]).is_ok());
    }

    #[test]
    fn file_backed_master_key() {
        // Exercises the file path only (FLUSSO_VAULT_FILE_ONLY semantics without touching
        // process env, which would race with other tests).
        let dir = tempfile::tempdir().unwrap();
        let paths = DataPaths::at(dir.path());
        paths.ensure().unwrap();
        let key = random_key();
        write_key_file(&paths.master_key_path(), &key).unwrap();
        assert!(write_key_file(&paths.master_key_path(), &key).is_err(), "never overwrites a key file");
        assert_eq!(*read_key_file(&paths.master_key_path()).unwrap().unwrap(), *key);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(paths.master_key_path()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert!(read_key_file(&dir.path().join("missing.key")).unwrap().is_none());
        std::fs::write(dir.path().join("bad.key"), "c2hvcnQ=").unwrap();
        assert!(read_key_file(&dir.path().join("bad.key")).is_err());
        assert!(keyring_account(&paths).starts_with("master-key-"));
    }

    #[test]
    fn open_file_only_lifecycle() {
        let dir = tempfile::tempdir().unwrap();
        let paths = DataPaths::at(dir.path());
        paths.ensure().unwrap();
        let s = Store::open(paths.db_path()).unwrap();

        let v = SecretVault::open_file_only(s.clone(), &paths).unwrap();
        assert_eq!(v.source(), MasterKeySource::File);
        assert!(paths.master_key_path().is_file());
        v.put("mail:a", "secret").unwrap();

        // reopening uses the same key
        let v2 = SecretVault::open_file_only(s.clone(), &paths).unwrap();
        assert_eq!(v2.get("mail:a").unwrap().unwrap().as_str(), "secret");

        // a lost key is never silently replaced
        std::fs::remove_file(paths.master_key_path()).unwrap();
        assert!(matches!(SecretVault::open_file_only(s.clone(), &paths), Err(CoreError::MasterKey(_))));

        // explicit reset wipes secrets and creates a new key
        let v3 = SecretVault::reset_inner(s.clone(), &paths, true).unwrap();
        assert!(v3.get("mail:a").unwrap().is_none());
        v3.put("mail:a", "new").unwrap();
        assert_eq!(SecretVault::open_file_only(s, &paths).unwrap().get("mail:a").unwrap().unwrap().as_str(), "new");
    }
}
