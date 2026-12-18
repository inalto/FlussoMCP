//! Configuration export / import, database backups and restore (DESIGN.md section 8).
//!
//! # Export
//! [`export_config`] builds a [`ConfigBundle`] (`*.flusso.json`): settings (without the
//! runtime switches `server.paused` / `approval.auto_all_until`), tags and taggings, mail
//! accounts, categories, folders, API keys (hashes only), tool policies, auto rules and
//! guidelines. Secrets are excluded unless a passphrase is given: then they are encrypted
//! with a key derived by Argon2id (random salt) and XChaCha20-Poly1305.
//!
//! # Import
//! [`preview_import`] counts items and lists conflicts; [`apply_import`] applies the bundle in
//! a single transaction:
//! - `merge`: items are added or updated by id. A tag / category whose *name* already exists
//!   under another id is merged into the existing one (references are remapped).
//! - `replace`: the whole configuration is replaced (history of actions and activity is
//!   kept). Secrets not referenced by the imported accounts/folders are deleted.
//!
//! In both modes the runtime switches are never imported (an import cannot enable
//! auto-approve), and `secret_ref`s pointing to secrets that do not exist are cleared, so
//! the UI shows "password missing".
//!
//! A bundle is untrusted input (it may come from someone else), so the import never weakens
//! security on its own: `server.bind_lan` is never imported (the current value stays), API
//! keys never arrive with `auto_approve` (they get `inherit`) and never replace an existing
//! key that has a different id or hash, and an account / folder whose server changes loses
//! its stored password (it would otherwise be sent to the new server). Everything that lets
//! actions run without asking (auto rules, `auto` tool policies, keys allowed to execute) is
//! listed in the preview warnings.
//!
//! # Backup and restore
//! [`backup_now`] writes a consistent copy with `VACUUM INTO` to
//! `<data>/backups/flusso-YYYYMMDD-HHMMSS.db` (UTC) and keeps the newest `keep` of them.
//! Restoring cannot happen under an open connection, so it is two-step:
//! [`schedule_restore`] validates the backup and writes `<data>/restore.pending`; at the next
//! start the shell calls [`apply_pending_restore`] **before** `Store::open`, which saves the
//! current database as `backups/pre-restore-YYYYMMDD-HHMMSS.db` (never rotated) and swaps the
//! files. Backups contain secrets encrypted with this machine's master key: they restore
//! secrets only where that key is available.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rusqlite::{OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::error::{CoreError, Result};
use crate::models::*;
use crate::paths::DataPaths;
use crate::secrets::{CANARY_REF, SealedSecret, SecretVault};
use crate::store::{ApiKeyRecord, SCHEMA_VERSION, Store};
use crate::util::{Timestamp, b64_decode, b64_encode, now};

/// Version of the export format written by this build.
pub const CONFIG_FORMAT_VERSION: u32 = 1;
/// Suggested file extension of exports.
pub const CONFIG_FILE_EXTENSION: &str = "flusso.json";
const APP_MARKER: &str = "FlussoMCP";

// Argon2id cost (memory in KiB). Lower in unit tests to keep them fast.
const KDF_M_COST: u32 = if cfg!(test) { 1024 } else { 64 * 1024 };
const KDF_T_COST: u32 = if cfg!(test) { 1 } else { 3 };
const KDF_P_COST: u32 = 1;
// Upper bounds accepted when reading a bundle (a hostile file must not exhaust memory).
const KDF_MAX_M_COST: u32 = 1024 * 1024;
const KDF_MAX_T_COST: u32 = 20;

// ---------------------------------------------------------------------------------------------
// Bundle types
// ---------------------------------------------------------------------------------------------

/// Argon2id parameters and salt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KdfParams {
    /// Always `argon2id`.
    pub algorithm: String,
    /// Memory in KiB.
    pub m_cost: u32,
    pub t_cost: u32,
    pub p_cost: u32,
    /// Base64.
    pub salt: String,
}

/// Passphrase-encrypted secrets: plaintext is the JSON object `{ ref: value }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncryptedSecrets {
    pub kdf: KdfParams,
    /// Always `xchacha20poly1305`.
    pub cipher: String,
    /// Base64, 24 bytes.
    pub nonce: String,
    /// Base64.
    pub ciphertext: String,
    pub count: u32,
}

/// Content of a `*.flusso.json` file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConfigBundle {
    pub format_version: u32,
    /// Always `FlussoMCP`.
    pub app: String,
    pub app_version: String,
    pub exported_at: Timestamp,
    pub settings: Settings,
    #[serde(default)]
    pub tags: Vec<Tag>,
    #[serde(default)]
    pub taggings: Vec<Tagging>,
    #[serde(default)]
    pub mail_accounts: Vec<MailAccount>,
    #[serde(default)]
    pub categories: Vec<Category>,
    #[serde(default)]
    pub folders: Vec<Folder>,
    #[serde(default)]
    pub api_keys: Vec<ApiKeyRecord>,
    #[serde(default)]
    pub tool_settings: Vec<ToolSettings>,
    #[serde(default)]
    pub auto_rules: Vec<AutoRule>,
    #[serde(default)]
    pub guidelines: Vec<Guideline>,
    /// Telegram chats the user allowed or blocked (never approvers, messages or the bot identity).
    #[serde(default)]
    pub telegram_chats: Vec<TelegramChatExport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secrets: Option<EncryptedSecrets>,
}

/// A Telegram chat in an export: what is needed to recognise it again, nothing about its content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramChatExport {
    pub id: String,
    pub tg_chat_id: i64,
    pub kind: TelegramChatKind,
    pub title: String,
    #[serde(default)]
    pub username: Option<String>,
    /// `allowed` or `blocked`. An allowed chat is imported as `pending`.
    pub access: TelegramChatAccess,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportMode {
    Merge,
    Replace,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportCounts {
    pub tags: u32,
    pub taggings: u32,
    pub mail_accounts: u32,
    pub categories: u32,
    pub folders: u32,
    pub api_keys: u32,
    pub tool_settings: u32,
    pub auto_rules: u32,
    pub guidelines: u32,
    pub secrets: u32,
    #[serde(default)]
    pub telegram_chats: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictResolution {
    /// Same id exists: merge updates it.
    UpdateExisting,
    /// Same name under another id: merge maps the incoming item onto the existing one.
    MergeByName,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportConflict {
    /// `tag`, `category`, `mail_account`, `folder`, `api_key`, `auto_rule`, `guideline`.
    pub kind: String,
    pub id: String,
    pub name: String,
    pub resolution: ConflictResolution,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportPreview {
    pub format_version: u32,
    pub app_version: String,
    pub exported_at: Timestamp,
    pub counts: ImportCounts,
    /// Conflicts relevant to `merge` (in `replace` everything is overwritten).
    pub conflicts: Vec<ImportConflict>,
    /// The bundle carries encrypted secrets (a passphrase is needed to import them).
    pub has_secrets: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportReport {
    pub mode: ImportMode,
    pub counts: ImportCounts,
    pub warnings: Vec<String>,
}

/// Result of the `config_import_pick` command: the chosen file and its preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportSelection {
    pub path: String,
    pub preview: ImportPreview,
}

// ---------------------------------------------------------------------------------------------
// Passphrase crypto
// ---------------------------------------------------------------------------------------------

fn derive_key(passphrase: &str, kdf: &KdfParams) -> Result<Zeroizing<[u8; 32]>> {
    if kdf.algorithm != "argon2id" {
        return Err(CoreError::UnsupportedFormat(format!("unknown KDF '{}'", kdf.algorithm)));
    }
    if kdf.m_cost > KDF_MAX_M_COST || kdf.t_cost > KDF_MAX_T_COST || kdf.p_cost == 0 || kdf.p_cost > 16 {
        return Err(CoreError::UnsupportedFormat("KDF parameters out of the accepted range".into()));
    }
    let salt = b64_decode(&kdf.salt)?;
    let params = argon2::Params::new(kdf.m_cost, kdf.t_cost, kdf.p_cost, Some(32))
        .map_err(|e| CoreError::Crypto(format!("invalid KDF parameters: {e}")))?;
    let argon = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut key = Zeroizing::new([0u8; 32]);
    argon
        .hash_password_into(passphrase.as_bytes(), &salt, &mut key[..])
        .map_err(|e| CoreError::Crypto(format!("key derivation failed: {e}")))?;
    Ok(key)
}

fn encrypt_secrets(passphrase: &str, secrets: &BTreeMap<String, Zeroizing<String>>) -> Result<EncryptedSecrets> {
    if passphrase.chars().count() < 8 {
        return Err(CoreError::InvalidInput("the passphrase must be at least 8 characters".into()));
    }
    let mut salt = [0u8; 16];
    rand::fill(&mut salt[..]);
    let kdf = KdfParams {
        algorithm: "argon2id".into(),
        m_cost: KDF_M_COST,
        t_cost: KDF_T_COST,
        p_cost: KDF_P_COST,
        salt: b64_encode(&salt),
    };
    let key = derive_key(passphrase, &kdf)?;
    let cipher = XChaCha20Poly1305::new_from_slice(&key[..]).map_err(|e| CoreError::Crypto(e.to_string()))?;
    let plain_map: BTreeMap<&str, &str> = secrets.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let plaintext = Zeroizing::new(serde_json::to_vec(&plain_map)?);
    let mut nonce = [0u8; 24];
    rand::fill(&mut nonce[..]);
    let ciphertext = cipher
        .encrypt(&XNonce::from(nonce), plaintext.as_slice())
        .map_err(|_| CoreError::Crypto("encryption failed".into()))?;
    Ok(EncryptedSecrets {
        kdf,
        cipher: "xchacha20poly1305".into(),
        nonce: b64_encode(&nonce),
        ciphertext: b64_encode(&ciphertext),
        count: secrets.len() as u32,
    })
}

fn decrypt_secrets(passphrase: &str, enc: &EncryptedSecrets) -> Result<BTreeMap<String, Zeroizing<String>>> {
    if enc.cipher != "xchacha20poly1305" {
        return Err(CoreError::UnsupportedFormat(format!("unknown cipher '{}'", enc.cipher)));
    }
    let key = derive_key(passphrase, &enc.kdf)?;
    let cipher = XChaCha20Poly1305::new_from_slice(&key[..]).map_err(|e| CoreError::Crypto(e.to_string()))?;
    let nonce_bytes = b64_decode(&enc.nonce)?;
    let nonce = XNonce::try_from(nonce_bytes.as_slice()).map_err(|_| CoreError::WrongPassphrase)?;
    let ciphertext = b64_decode(&enc.ciphertext)?;
    let plain = Zeroizing::new(cipher.decrypt(&nonce, ciphertext.as_slice()).map_err(|_| CoreError::WrongPassphrase)?);
    let map: BTreeMap<String, String> = serde_json::from_slice(&plain).map_err(|_| CoreError::WrongPassphrase)?;
    Ok(map.into_iter().map(|(k, v)| (k, Zeroizing::new(v))).collect())
}

// ---------------------------------------------------------------------------------------------
// Export
// ---------------------------------------------------------------------------------------------

/// Builds an export. With `passphrase` (min 8 characters) the secrets are included,
/// encrypted; `vault` is then required.
pub fn export_config(store: &Store, vault: Option<&SecretVault>, passphrase: Option<&str>) -> Result<ConfigBundle> {
    let secrets = match passphrase.filter(|p| !p.is_empty()) {
        Some(p) => {
            let vault = vault.ok_or_else(|| CoreError::InvalidInput("the vault is needed to export secrets".into()))?;
            Some(encrypt_secrets(p, &vault.decrypt_all()?)?)
        }
        None => None,
    };
    let mut settings = store.get_settings()?;
    // Runtime switches are not configuration.
    let defaults = Settings::default();
    settings.server.paused = defaults.server.paused;
    settings.approval.auto_all_until = defaults.approval.auto_all_until;
    // Chats the user decided about; pending ones (anybody can write to a bot) stay out.
    let telegram_chats: Vec<TelegramChatExport> = store
        .list_telegram_chats()?
        .into_iter()
        .filter(|c| c.access != TelegramChatAccess::Pending)
        .map(|c| TelegramChatExport {
            id: c.id,
            tg_chat_id: c.tg_chat_id,
            kind: c.kind,
            title: c.title,
            username: c.username,
            access: c.access,
        })
        .collect();
    let exported_chats: HashSet<&str> = telegram_chats.iter().map(|c| c.id.as_str()).collect();
    let taggings = store
        .list_taggings()?
        .into_iter()
        .filter(|t| t.target_kind != TagTargetKind::TelegramChat || exported_chats.contains(t.target_id.as_str()))
        .collect();
    Ok(ConfigBundle {
        format_version: CONFIG_FORMAT_VERSION,
        app: APP_MARKER.into(),
        app_version: env!("CARGO_PKG_VERSION").into(),
        exported_at: now(),
        settings,
        tags: store.list_tags()?,
        taggings,
        mail_accounts: store.list_mail_accounts()?,
        categories: store.list_categories()?,
        folders: store.list_folders()?,
        api_keys: store.list_api_key_records()?,
        tool_settings: store.list_tool_settings()?,
        auto_rules: store.list_auto_rules()?,
        guidelines: store.list_guidelines()?,
        telegram_chats,
        secrets,
    })
}

/// Pretty JSON of a bundle.
pub fn bundle_to_json(bundle: &ConfigBundle) -> Result<String> {
    Ok(serde_json::to_string_pretty(bundle)?)
}

/// Parses and checks a bundle (`app` marker and supported `format_version`).
pub fn parse_bundle(json: &str) -> Result<ConfigBundle> {
    let probe: serde_json::Value = serde_json::from_str(json)?;
    if probe.get("app").and_then(|v| v.as_str()) != Some(APP_MARKER) {
        return Err(CoreError::UnsupportedFormat("not a FlussoMCP configuration file".into()));
    }
    let version = probe.get("format_version").and_then(|v| v.as_u64()).unwrap_or(0);
    if version == 0 || version > u64::from(CONFIG_FORMAT_VERSION) {
        return Err(CoreError::UnsupportedFormat(format!(
            "configuration format {version} is not supported by this version (max {CONFIG_FORMAT_VERSION})"
        )));
    }
    Ok(serde_json::from_value(probe)?)
}

/// Writes a bundle to a file (atomically: temp file + rename).
pub fn write_bundle(path: &Path, bundle: &ConfigBundle) -> Result<()> {
    let json = bundle_to_json(bundle)?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Reads and parses a bundle file.
pub fn read_bundle(path: &Path) -> Result<ConfigBundle> {
    parse_bundle(&std::fs::read_to_string(path)?)
}

// ---------------------------------------------------------------------------------------------
// Import
// ---------------------------------------------------------------------------------------------

fn bundle_counts(b: &ConfigBundle) -> ImportCounts {
    ImportCounts {
        tags: b.tags.len() as u32,
        taggings: b.taggings.len() as u32,
        mail_accounts: b.mail_accounts.len() as u32,
        categories: b.categories.len() as u32,
        folders: b.folders.len() as u32,
        api_keys: b.api_keys.len() as u32,
        tool_settings: b.tool_settings.len() as u32,
        auto_rules: b.auto_rules.len() as u32,
        guidelines: b.guidelines.len() as u32,
        secrets: b.secrets.as_ref().map_or(0, |s| s.count),
        telegram_chats: b.telegram_chats.len() as u32,
    }
}

/// Counts, conflicts and warnings, without changing anything.
pub fn preview_import(store: &Store, bundle: &ConfigBundle) -> Result<ImportPreview> {
    let mut conflicts = Vec::new();
    let mut push = |kind: &str, id: &str, name: &str, resolution| {
        conflicts.push(ImportConflict { kind: kind.into(), id: id.into(), name: name.into(), resolution })
    };

    let tags = store.list_tags()?;
    for t in &bundle.tags {
        if tags.iter().any(|x| x.id == t.id) {
            push("tag", &t.id, &t.name, ConflictResolution::UpdateExisting);
        } else if tags.iter().any(|x| x.name.eq_ignore_ascii_case(&t.name)) {
            push("tag", &t.id, &t.name, ConflictResolution::MergeByName);
        }
    }
    let cats = store.list_categories()?;
    for c in &bundle.categories {
        if cats.iter().any(|x| x.id == c.id) {
            push("category", &c.id, &c.name, ConflictResolution::UpdateExisting);
        } else if cats.iter().any(|x| x.name.eq_ignore_ascii_case(&c.name)) {
            push("category", &c.id, &c.name, ConflictResolution::MergeByName);
        }
    }
    let ids = |v: Vec<String>| v.into_iter().collect::<HashSet<_>>();
    let accounts = ids(store.list_mail_accounts()?.into_iter().map(|a| a.id).collect());
    for a in bundle.mail_accounts.iter().filter(|a| accounts.contains(&a.id)) {
        push("mail_account", &a.id, &a.name, ConflictResolution::UpdateExisting);
    }
    let folders = ids(store.list_folders()?.into_iter().map(|f| f.id).collect());
    for f in bundle.folders.iter().filter(|f| folders.contains(&f.id)) {
        push("folder", &f.id, &f.name, ConflictResolution::UpdateExisting);
    }
    let keys = ids(store.list_api_keys()?.into_iter().map(|k| k.id).collect());
    for k in bundle.api_keys.iter().filter(|k| keys.contains(&k.key.id)) {
        push("api_key", &k.key.id, &k.key.name, ConflictResolution::UpdateExisting);
    }
    let rules = ids(store.list_auto_rules()?.into_iter().map(|r| r.id).collect());
    for r in bundle.auto_rules.iter().filter(|r| rules.contains(&r.id)) {
        push("auto_rule", &r.id, &r.tool, ConflictResolution::UpdateExisting);
    }
    let guides = ids(store.list_guidelines()?.into_iter().map(|g| g.id).collect());
    for g in bundle.guidelines.iter().filter(|g| guides.contains(&g.id)) {
        push("guideline", &g.id, &g.title, ConflictResolution::UpdateExisting);
    }

    Ok(ImportPreview {
        format_version: bundle.format_version,
        app_version: bundle.app_version.clone(),
        exported_at: bundle.exported_at,
        counts: bundle_counts(bundle),
        conflicts,
        has_secrets: bundle.secrets.is_some(),
        warnings: {
            let mut w = store.with_conn(|c| plan_import(c, bundle))?.warnings;
            w.extend(bundle_warnings(bundle));
            w
        },
    })
}

fn bundle_warnings(bundle: &ConfigBundle) -> Vec<String> {
    let mut w = Vec::new();
    for f in &bundle.folders {
        if let FolderConfig::Local(c) = &f.config
            && !Path::new(&c.path).is_dir()
        {
            w.push(format!("Cartella «{}»: il percorso {} non esiste su questo computer", f.name, c.path));
        }
    }
    let cat_ids: HashSet<&str> = bundle.categories.iter().map(|c| c.id.as_str()).collect();
    for f in &bundle.folders {
        if !cat_ids.contains(f.category_id.as_str()) {
            w.push(format!("La cartella «{}» usa una categoria che non è nel file", f.name));
        }
    }
    w
}

/// What the import changes from the current state, for the security warnings.
struct ImportPlan {
    /// Ids of bundle keys that are skipped (they would replace another key).
    skipped_keys: HashSet<String>,
    /// Secret refs dropped because the account / folder now points to another server.
    dropped_secrets: Vec<String>,
    warnings: Vec<String>,
}

fn rule_scope_label(r: &AutoRule) -> String {
    let who = if r.api_key_id.is_some() { "da una chiave precisa" } else { "da qualunque chiave" };
    let what = if r.resource_id.is_some() { "su una risorsa precisa" } else { "su qualunque risorsa" };
    format!("{who}, {what}")
}

/// Security review of a bundle against the current store (preview and apply use the same).
fn plan_import(conn: &rusqlite::Connection, bundle: &ConfigBundle) -> Result<ImportPlan> {
    let mut warnings = Vec::new();
    let current = crate::store::read_settings_conn(conn)?;
    if bundle.settings.server.bind_lan && !current.server.bind_lan {
        warnings.push(
            "ATTENZIONE: il file chiede di rendere il server MCP raggiungibile dalla rete locale (LAN). \
             Questa impostazione non viene importata: attivala a mano in Impostazioni solo se ti serve."
                .to_owned(),
        );
    }

    let existing: Vec<(String, String)> = {
        let mut st = conn.prepare("SELECT id, hash FROM api_keys")?;
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut skipped_keys = HashSet::new();
    for k in &bundle.api_keys {
        let same_id_other_hash = existing.iter().any(|(id, h)| *id == k.key.id && *h != k.hash);
        let same_hash_other_id = existing.iter().any(|(id, h)| *h == k.hash && *id != k.key.id);
        if same_id_other_hash || same_hash_other_id {
            skipped_keys.insert(k.key.id.clone());
            warnings
                .push(format!("Chiave API «{}» non importata: sostituirebbe una chiave esistente diversa", k.key.name));
            continue;
        }
        if k.key.scopes.approval == KeyApproval::AutoApprove {
            warnings.push(format!(
                "ATTENZIONE: la chiave API «{}» chiedeva l'approvazione automatica di tutto: viene importata \
                 con la politica normale (le azioni chiederanno conferma)",
                k.key.name
            ));
        }
        let tg = &k.key.scopes.telegram;
        if tg.chats != Selector::None && (tg.read || tg.send) && k.key.revoked_at.is_none() {
            warnings.push(format!(
                "ATTENZIONE: la chiave API «{}» ha permessi Telegram ({}) sulle chat che autorizzi",
                k.key.name,
                match (tg.read, tg.send) {
                    (true, true) => "leggere i messaggi e proporre invii",
                    (true, false) => "leggere i messaggi",
                    _ => "proporre invii",
                }
            ));
        }
        if k.key.scopes.allow_execute && k.key.revoked_at.is_none() {
            warnings.push(format!(
                "ATTENZIONE: la chiave API «{}» può chiedere azioni esecutive (invio email, scrittura e \
                 cancellazione di file). Chi conosce questa chiave può usarla: importala solo se l'hai creata tu",
                k.key.name
            ));
        }
    }

    for t in &bundle.tool_settings {
        if t.enabled && t.approval == ToolApproval::Auto {
            warnings.push(format!(
                "ATTENZIONE: lo strumento «{}» sarà eseguito senza chiedere conferma (politica «auto»)",
                t.tool
            ));
        }
    }
    for r in bundle.auto_rules.iter().filter(|r| r.enabled) {
        warnings.push(format!(
            "ATTENZIONE: regola automatica: «{}» richiesto {} verrà approvato ed eseguito senza chiedere",
            r.tool,
            rule_scope_label(r)
        ));
    }

    let mut dropped_secrets = Vec::new();
    for a in &bundle.mail_accounts {
        if let Ok(cur) = crate::store::get_account_conn(conn, &a.id) {
            let moved = !cur.imap_host.trim().eq_ignore_ascii_case(a.imap_host.trim())
                || !cur.smtp_host.trim().eq_ignore_ascii_case(a.smtp_host.trim())
                || cur.username.trim() != a.username.trim();
            if moved {
                dropped_secrets.push(mail_secret_ref(&a.id));
                warnings.push(format!(
                    "Account «{}»: il server o l'utente cambiano, la password salvata non viene riusata \
                     (andrà inserita di nuovo)",
                    a.name
                ));
            }
        }
    }
    for f in &bundle.folders {
        let cur = crate::store::get_folder_conn(conn, &f.id).ok();
        if let Some(cur) = cur
            && cur.config != f.config
            && !matches!(f.config, FolderConfig::Local(_))
        {
            dropped_secrets.push(folder_secret_ref(&f.id));
            warnings.push(format!(
                "Cartella «{}»: il server cambia, le credenziali salvate non vengono riusate (andranno inserite \
                 di nuovo)",
                f.name
            ));
        }
    }
    if bundle.telegram_chats.iter().any(|c| c.access == TelegramChatAccess::Allowed) {
        warnings.push(
            "Le chat Telegram del file arrivano come «nuove»: l'IA non le vede finché non le autorizzi di nuovo \
             nella pagina Telegram."
                .to_owned(),
        );
    }
    // The names of the secrets are encrypted with the rest: before the passphrase is given
    // nobody can tell whether a bot token is among them, so the user is told what it would mean.
    let local_bot: bool =
        conn.query_row("SELECT EXISTS(SELECT 1 FROM secrets WHERE ref = ?1)", [TELEGRAM_SECRET_REF], |r| r.get(0))?;
    if bundle.secrets.is_some() && !local_bot {
        warnings.push(TELEGRAM_TOKEN_PREVIEW_WARNING.to_owned());
    }
    Ok(ImportPlan { skipped_keys, dropped_secrets, warnings })
}

/// Shown before an import that may bring a bot token (see [`plan_import`]).
const TELEGRAM_TOKEN_PREVIEW_WARNING: &str = "ATTENZIONE: se tra le password del file c'è il token di un bot Telegram, \
     viene importato (a bot spento). Chiunque abbia questo file e la sua passphrase può usare quel bot: leggere i \
     messaggi che riceve e scrivere a suo nome. Se il file è passato da altre mani, rigenera il token da BotFather \
     (/revoke) prima di riaccendere il bot.";

/// Applies a bundle in one transaction (see module docs). With encrypted secrets in the
/// bundle: `passphrase` + `vault` import them (wrong passphrase -> `WrongPassphrase`, nothing
/// changed); without a passphrase they are skipped with a warning.
pub fn apply_import(
    store: &Store,
    vault: Option<&SecretVault>,
    bundle: &ConfigBundle,
    mode: ImportMode,
    passphrase: Option<&str>,
) -> Result<ImportReport> {
    let mut warnings = bundle_warnings(bundle);

    // 1. Secrets: decrypt and re-seal with this machine's key before touching the DB.
    let mut sealed: Vec<(String, SealedSecret)> = Vec::new();
    if let Some(enc) = &bundle.secrets {
        match (passphrase.filter(|p| !p.is_empty()), vault) {
            (Some(p), Some(v)) => {
                for (r, value) in decrypt_secrets(p, enc)? {
                    if r == CANARY_REF {
                        continue;
                    }
                    let s = v.seal(&r, &value)?;
                    sealed.push((r, s));
                }
            }
            (Some(_), None) => warnings.push("Password non importate: l'archivio dei segreti non è disponibile".into()),
            (None, _) => warnings.push("Password non importate: nessuna passphrase indicata".into()),
        }
    }

    // Bundles from older versions may carry a longer wait than the engine honours (45 s).
    let mut bundle_settings = bundle.settings.clone();
    bundle_settings.approval.wait_seconds = bundle_settings.approval.wait_seconds.min(crate::store::MAX_WAIT_SECONDS);
    let settings_ok = match crate::store::settings_validate(&bundle_settings) {
        Ok(()) => true,
        Err(e) => {
            warnings.push(format!("Impostazioni non importate: {e}"));
            false
        }
    };

    let (counts, plan, telegram_warnings) = store.with_tx(|tx| {
        // Reviewed against the state before any change (replace mode deletes first).
        let plan = plan_import(tx, bundle)?;
        let mut counts = ImportCounts::default();
        let mut telegram_warnings: Vec<String> = Vec::new();
        // The local bot always wins: a file never replaces the bot of this installation.
        let local_bot: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM secrets WHERE ref = ?1)",
            [TELEGRAM_SECRET_REF],
            |r| r.get(0),
        )?;
        let imports_bot = !local_bot && sealed.iter().any(|(r, _)| r == TELEGRAM_SECRET_REF);
        if local_bot && sealed.iter().any(|(r, _)| r == TELEGRAM_SECRET_REF) {
            telegram_warnings
                .push("Il bot Telegram del file non è stato importato: resta quello già configurato qui.".into());
        }
        if mode == ImportMode::Replace {
            tx.execute_batch(
                "DELETE FROM taggings; DELETE FROM auto_rules; DELETE FROM tool_settings; DELETE FROM guidelines;
                 DELETE FROM api_keys; DELETE FROM folders; DELETE FROM categories; DELETE FROM mail_accounts;
                 DELETE FROM tags;",
            )?;
        }

        // Tags (with remap by name in merge mode).
        let mut tag_map: HashMap<String, String> = HashMap::new();
        for t in &bundle.tags {
            let by_id: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM tags WHERE id = ?1)", [&t.id], |r| r.get(0))?;
            let by_name: Option<String> = tx
                .query_row("SELECT id FROM tags WHERE name = ?1 AND id != ?2", params![t.name, t.id], |r| r.get(0))
                .optional()?;
            if by_id {
                if by_name.is_some() {
                    tx.execute(
                        "UPDATE tags SET color = ?2, description = ?3 WHERE id = ?1",
                        params![t.id, t.color, t.description],
                    )?;
                    warnings.push(format!("Il tag «{}» mantiene il nome attuale (nome già usato)", t.name));
                } else {
                    tx.execute(
                        "UPDATE tags SET name = ?2, color = ?3, description = ?4 WHERE id = ?1",
                        params![t.id, t.name, t.color, t.description],
                    )?;
                }
                tag_map.insert(t.id.clone(), t.id.clone());
            } else if let Some(existing) = by_name {
                tag_map.insert(t.id.clone(), existing);
            } else {
                tx.execute(
                    "INSERT INTO tags(id, name, color, description, builtin) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![t.id, t.name, t.color, t.description, t.builtin],
                )?;
                tag_map.insert(t.id.clone(), t.id.clone());
            }
            counts.tags += 1;
        }
        let map_tag = |id: &str| tag_map.get(id).cloned().unwrap_or_else(|| id.to_owned());

        // Telegram chats: matched by Telegram id; never allowed by an import.
        let mut chat_map: HashMap<String, String> = HashMap::new();
        for c in &bundle.telegram_chats {
            let title = crate::telegram::clean_label(&c.title);
            let local = crate::store::upsert_imported_chat(
                tx,
                &c.id,
                c.tg_chat_id,
                c.kind,
                if title.is_empty() { "Chat" } else { &title },
                c.username.as_deref(),
                c.access,
            )?;
            chat_map.insert(c.id.clone(), local);
            counts.telegram_chats += 1;
        }
        let map_chat = |id: &str| chat_map.get(id).cloned().unwrap_or_else(|| id.to_owned());

        // Categories (same strategy).
        let mut cat_map: HashMap<String, String> = HashMap::new();
        for c in &bundle.categories {
            let by_id: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM categories WHERE id = ?1)", [&c.id], |r| r.get(0))?;
            let by_name: Option<String> = tx
                .query_row("SELECT id FROM categories WHERE name = ?1 AND id != ?2", params![c.name, c.id], |r| r.get(0))
                .optional()?;
            if by_id {
                let name_sql = if by_name.is_some() { "name" } else { "?2" };
                tx.execute(
                    &format!("UPDATE categories SET name = {name_sql}, icon = ?3, color = ?4, sort = ?5 WHERE id = ?1"),
                    params![c.id, c.name, c.icon, c.color, c.sort],
                )?;
                cat_map.insert(c.id.clone(), c.id.clone());
            } else if let Some(existing) = by_name {
                cat_map.insert(c.id.clone(), existing);
            } else {
                crate::store::insert_category(tx, c)?;
                cat_map.insert(c.id.clone(), c.id.clone());
            }
            counts.categories += 1;
        }

        for a in &bundle.mail_accounts {
            tx.execute("DELETE FROM mail_accounts WHERE id = ?1", [&a.id])?;
            crate::store::insert_account(tx, a)?;
            counts.mail_accounts += 1;
        }

        for f in &bundle.folders {
            let mut f = f.clone();
            f.category_id = cat_map.get(&f.category_id).cloned().unwrap_or(f.category_id);
            let cat_exists: bool =
                tx.query_row("SELECT EXISTS(SELECT 1 FROM categories WHERE id = ?1)", [&f.category_id], |r| r.get(0))?;
            if !cat_exists {
                // Put orphans in the first category (create one if there is none).
                let first: Option<String> =
                    tx.query_row("SELECT id FROM categories ORDER BY sort LIMIT 1", [], |r| r.get(0)).optional()?;
                f.category_id = match first {
                    Some(id) => id,
                    None => {
                        let cat = Category {
                            id: CATEGORY_DOCUMENTS_ID.into(),
                            name: "Documenti".into(),
                            icon: "file-text".into(),
                            color: "#0B6E79".into(),
                            sort: 0,
                        };
                        crate::store::insert_category(tx, &cat)?;
                        cat.id
                    }
                };
            }
            tx.execute("DELETE FROM folders WHERE id = ?1", [&f.id])?;
            crate::store::insert_folder(tx, &f)?;
            counts.folders += 1;
        }

        for k in &bundle.api_keys {
            if plan.skipped_keys.contains(&k.key.id) {
                continue;
            }
            let mut k = k.clone();
            for sel in [
                &mut k.key.scopes.tools,
                &mut k.key.scopes.mail_accounts,
                &mut k.key.scopes.folders,
                &mut k.key.scopes.telegram.chats,
            ] {
                if let Some(ids) = sel.tag_ids_mut() {
                    for id in ids.iter_mut() {
                        *id = map_tag(id);
                    }
                }
            }
            if let Selector::Only(ids) = &mut k.key.scopes.telegram.chats {
                for id in ids.iter_mut() {
                    *id = map_chat(id);
                }
            }
            // An imported key never skips the approval queue on its own.
            if k.key.scopes.approval == KeyApproval::AutoApprove {
                k.key.scopes.approval = KeyApproval::Inherit;
            }
            // Same id and same hash only (checked by the plan): a key is never swapped for another.
            tx.execute("DELETE FROM api_keys WHERE id = ?1 AND hash = ?2", params![k.key.id, k.hash])?;
            if tx.query_row("SELECT EXISTS(SELECT 1 FROM api_keys WHERE id = ?1 OR hash = ?2)", params![k.key.id, k.hash], |r| r.get::<_, bool>(0))? {
                continue;
            }
            crate::store::insert_api_key_record(tx, &k)?;
            counts.api_keys += 1;
        }

        for t in &bundle.tool_settings {
            crate::store::upsert_tool_settings(tx, t)?;
            counts.tool_settings += 1;
        }

        for r in &bundle.auto_rules {
            tx.execute("DELETE FROM auto_rules WHERE id = ?1", [&r.id])?;
            let mut r = r.clone();
            if r.resource_kind == Some(ResourceKind::TelegramChat) {
                r.resource_id = r.resource_id.as_deref().map(map_chat);
            }
            crate::store::insert_rule(tx, &r)?;
            counts.auto_rules += 1;
        }

        for g in &bundle.guidelines {
            tx.execute("DELETE FROM guidelines WHERE id = ?1", [&g.id])?;
            crate::store::insert_guideline(tx, g)?;
            counts.guidelines += 1;
        }

        // Taggings: the bundle's tag set wins for every target it describes.
        let mut targets: HashSet<(TagTargetKind, String)> = HashSet::new();
        targets.extend(bundle.mail_accounts.iter().map(|a| (TagTargetKind::MailAccount, a.id.clone())));
        targets.extend(bundle.folders.iter().map(|f| (TagTargetKind::Folder, f.id.clone())));
        targets.extend(bundle.guidelines.iter().map(|g| (TagTargetKind::Guideline, g.id.clone())));
        targets.extend(bundle.tool_settings.iter().map(|t| (TagTargetKind::Tool, t.tool.clone())));
        let map_target = |kind: TagTargetKind, id: &str| match kind {
            TagTargetKind::TelegramChat => map_chat(id),
            _ => id.to_owned(),
        };
        targets.extend(bundle.telegram_chats.iter().map(|c| (TagTargetKind::TelegramChat, map_chat(&c.id))));
        targets.extend(bundle.taggings.iter().map(|t| (t.target_kind, map_target(t.target_kind, &t.target_id))));
        for (kind, id) in &targets {
            tx.execute(
                "DELETE FROM taggings WHERE target_kind = ?1 AND target_id = ?2",
                params![kind.as_str(), id],
            )?;
        }
        for t in &bundle.taggings {
            let n = tx.execute(
                "INSERT OR IGNORE INTO taggings(tag_id, target_kind, target_id)
                 SELECT ?1, ?2, ?3 WHERE EXISTS(SELECT 1 FROM tags WHERE id = ?1)",
                params![map_tag(&t.tag_id), t.target_kind.as_str(), map_target(t.target_kind, &t.target_id)],
            )?;
            counts.taggings += n as u32;
        }

        if settings_ok {
            // Never exposes the server on the network: the current LAN setting is kept.
            let mut imported = bundle_settings.clone();
            let current = crate::store::read_settings_conn(tx)?;
            imported.server.bind_lan = current.server.bind_lan;
            // The Telegram preferences belong to this installation (who gets what, how much detail).
            imported.telegram = current.telegram;
            crate::store::write_settings(tx, &imported)?;
        }

        // A password must not follow an account / folder to a different server.
        for r in &plan.dropped_secrets {
            if !sealed.iter().any(|(s, _)| s == r) {
                tx.execute("DELETE FROM secrets WHERE ref = ?1", [r])?;
            }
        }

        for (r, s) in &sealed {
            if r == TELEGRAM_SECRET_REF && !imports_bot {
                continue;
            }
            crate::store::put_secret_raw_conn(tx, r, &s.nonce, &s.ciphertext)?;
            counts.secrets += 1;
        }
        if imports_bot {
            // A bot can be polled by one installation at a time, and this file may come from
            // another computer: the bot arrives switched off until the user has had a look.
            mark_telegram_for_review(tx)?;
            telegram_warnings.push(
                "ATTENZIONE: il token di un bot Telegram è stato importato, a bot spento. Chiunque abbia questo \
                 file e la sua passphrase può usare quel bot: se il file è passato da altre mani, rigenera il \
                 token da BotFather (/revoke) e incollalo nella pagina Telegram. Poi controlla approvatori e chat \
                 e riaccendi il bot. Un bot può essere usato da una sola installazione alla volta."
                    .into(),
            );
        }

        if mode == ImportMode::Replace {
            tx.execute(
                "DELETE FROM secrets WHERE ref != ?1 AND ref != ?2 AND ref NOT IN (
                    SELECT secret_ref FROM mail_accounts WHERE secret_ref IS NOT NULL
                    UNION SELECT secret_ref FROM folders WHERE secret_ref IS NOT NULL)",
                [CANARY_REF, TELEGRAM_SECRET_REF],
            )?;
        }
        tx.execute(
            "UPDATE mail_accounts SET secret_ref = NULL
             WHERE secret_ref IS NOT NULL AND secret_ref NOT IN (SELECT ref FROM secrets)",
            [],
        )?;
        tx.execute(
            "UPDATE folders SET secret_ref = NULL WHERE secret_ref IS NOT NULL AND secret_ref NOT IN (SELECT ref FROM secrets)",
            [],
        )?;
        crate::store::reseed_builtin_tags(tx)?;
        Ok((counts, plan, telegram_warnings))
    })?;
    // After the import the answer is known: the "if there is a token" notice has done its job.
    let mut all = plan.warnings;
    all.retain(|w| w != TELEGRAM_TOKEN_PREVIEW_WARNING);
    all.extend(telegram_warnings);
    all.extend(warnings);
    Ok(ImportReport { mode, counts, warnings: all })
}

/// Switches the bot off and asks for a review of approvers and chats (after an import that
/// brought a token, and after every restore). Works on any schema version: only `settings`.
fn mark_telegram_for_review(conn: &rusqlite::Connection) -> Result<()> {
    use crate::store::setting_keys as keys;
    for (key, value) in [(keys::TELEGRAM_ENABLED, "false"), (keys::INTERNAL_TELEGRAM_REVIEW, "true")] {
        conn.execute(
            "INSERT INTO settings(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
    }
    // The update offset of another moment (or another bot) must not be reused.
    conn.execute("DELETE FROM settings WHERE key = ?1", [keys::INTERNAL_TELEGRAM_OFFSET])?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Backups
// ---------------------------------------------------------------------------------------------

const BACKUP_PREFIX: &str = "flusso-";
const SAFETY_PREFIX: &str = "pre-restore-";
const STAMP: &str = "%Y%m%d-%H%M%S";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupInfo {
    pub file_name: String,
    pub size_bytes: u64,
    pub created_at: Timestamp,
    /// Copy taken automatically before a restore (`pre-restore-*.db`, not rotated).
    pub safety_copy: bool,
}

/// Restore scheduled for the next start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreScheduled {
    pub file_name: String,
    pub restart_required: bool,
}

/// `(timestamp, sequence)` from `<prefix>YYYYMMDD-HHMMSS[-N].db`.
fn parse_stamp(name: &str, prefix: &str) -> Option<(Timestamp, u32)> {
    let rest = name.strip_prefix(prefix)?.strip_suffix(".db")?;
    let stamp = rest.get(..15)?;
    let seq = match rest.get(15..)? {
        "" => 0,
        s => s.strip_prefix('-')?.parse().ok()?,
    };
    let ts = chrono::NaiveDateTime::parse_from_str(stamp, STAMP).ok()?.and_utc();
    Some((ts, seq))
}

fn backup_info(path: &Path) -> Option<BackupInfo> {
    let name = path.file_name()?.to_str()?.to_owned();
    let ((created, _), safety) = if let Some(t) = parse_stamp(&name, BACKUP_PREFIX) {
        (t, false)
    } else {
        (parse_stamp(&name, SAFETY_PREFIX)?, true)
    };
    let meta = std::fs::metadata(path).ok()?;
    meta.is_file().then_some(BackupInfo {
        file_name: name,
        size_bytes: meta.len(),
        created_at: created,
        safety_copy: safety,
    })
}

/// Backups in `dir`, newest first (missing dir = empty list).
pub fn list_backups(dir: &Path) -> Result<Vec<BackupInfo>> {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut out: Vec<BackupInfo> = rd.filter_map(|e| e.ok()).filter_map(|e| backup_info(&e.path())).collect();
    let seq = |b: &BackupInfo| {
        parse_stamp(&b.file_name, BACKUP_PREFIX)
            .or_else(|| parse_stamp(&b.file_name, SAFETY_PREFIX))
            .map_or(0, |(_, n)| n)
    };
    out.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(seq(b).cmp(&seq(a))));
    Ok(out)
}

/// Next free name for this second; the sequence always grows so ordering stays correct
/// even after rotation removed lower numbers.
fn unique_path(dir: &Path, prefix: &str, at: Timestamp) -> PathBuf {
    let stamp = at.format(STAMP).to_string();
    let next = list_backups(dir)
        .unwrap_or_default()
        .iter()
        .filter_map(|b| parse_stamp(&b.file_name, prefix))
        .filter(|(t, _)| t.format(STAMP).to_string() == stamp)
        .map(|(_, n)| n + 1)
        .max();
    let mut n = next.unwrap_or(0);
    loop {
        let name = if n == 0 { format!("{prefix}{stamp}.db") } else { format!("{prefix}{stamp}-{n}.db") };
        let path = dir.join(name);
        if !path.exists() {
            return path;
        }
        n += 1;
    }
}

fn vacuum_into(conn: &rusqlite::Connection, target: &Path) -> Result<()> {
    let target_str = target
        .to_str()
        .ok_or_else(|| CoreError::DataDir(format!("backup path is not valid UTF-8: {}", target.display())))?;
    conn.execute("VACUUM INTO ?1", [target_str])?;
    Ok(())
}

/// Consistent copy of the database into `dir`, then rotation keeping the newest `keep`
/// regular backups. Blocking (may take a moment on large databases).
pub fn backup_now(store: &Store, dir: &Path, keep: u32) -> Result<BackupInfo> {
    std::fs::create_dir_all(dir)?;
    let path = unique_path(dir, BACKUP_PREFIX, now());
    match store.path() {
        // A separate connection: the copy does not hold the store's connection lock, so MCP
        // calls and approvals keep working while a large database is copied (WAL readers do
        // not block the writer).
        Some(db) => {
            let conn = rusqlite::Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            conn.busy_timeout(std::time::Duration::from_secs(30))?;
            vacuum_into(&conn, &path)?;
        }
        None => store.with_conn(|c| vacuum_into(c, &path))?,
    }
    rotate_backups(dir, keep)?;
    backup_info(&path).ok_or_else(|| CoreError::DataDir("backup file not found after writing".into()))
}

/// Deletes regular backups beyond the newest `keep` (safety copies are never deleted).
pub fn rotate_backups(dir: &Path, keep: u32) -> Result<Vec<String>> {
    let mut removed = Vec::new();
    let regular: Vec<BackupInfo> = list_backups(dir)?.into_iter().filter(|b| !b.safety_copy).collect();
    for b in regular.iter().skip(keep.max(1) as usize) {
        std::fs::remove_file(dir.join(&b.file_name))?;
        removed.push(b.file_name.clone());
    }
    Ok(removed)
}

/// Daily automatic backup: makes one if no regular backup exists for today's local date.
pub fn backup_if_due(store: &Store, dir: &Path, keep: u32) -> Result<Option<BackupInfo>> {
    let today = chrono::Local::now().date_naive();
    let done_today = list_backups(dir)?
        .iter()
        .any(|b| !b.safety_copy && b.created_at.with_timezone(&chrono::Local).date_naive() == today);
    if done_today { Ok(None) } else { backup_now(store, dir, keep).map(Some) }
}

fn validate_backup_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && !name.contains(['/', '\\'])
        && !name.contains("..")
        && name.ends_with(".db")
        && (name.starts_with(BACKUP_PREFIX) || name.starts_with(SAFETY_PREFIX));
    if ok { Ok(()) } else { Err(CoreError::InvalidInput(format!("invalid backup name '{name}'"))) }
}

/// Opens a database file read-only and checks integrity and schema version.
pub fn validate_backup_file(path: &Path) -> Result<()> {
    let conn = rusqlite::Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let check: String = conn.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    if check != "ok" {
        return Err(CoreError::UnsupportedFormat(format!("backup is damaged: {check}")));
    }
    let version: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version == 0 || version > SCHEMA_VERSION {
        return Err(CoreError::UnsupportedFormat(format!("backup schema version {version} is not supported")));
    }
    Ok(())
}

/// Validates a backup and schedules it to be restored at next start.
pub fn schedule_restore(paths: &DataPaths, file_name: &str) -> Result<RestoreScheduled> {
    validate_backup_name(file_name)?;
    let path = paths.backups_dir().join(file_name);
    if !path.is_file() {
        return Err(CoreError::not_found("backup", file_name));
    }
    validate_backup_file(&path)?;
    std::fs::write(paths.restore_marker_path(), file_name)?;
    Ok(RestoreScheduled { file_name: file_name.into(), restart_required: true })
}

/// Backup scheduled for restore, if any.
pub fn pending_restore(paths: &DataPaths) -> Option<String> {
    std::fs::read_to_string(paths.restore_marker_path()).ok().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

/// Cancels a scheduled restore; returns whether one was pending.
pub fn cancel_restore(paths: &DataPaths) -> Result<bool> {
    match std::fs::remove_file(paths.restore_marker_path()) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Performs a scheduled restore. Call at startup **before** opening the [`Store`].
/// Returns the restored backup name. On error the current database is left in place and
/// the marker is removed (so a bad backup cannot block startup forever).
pub fn apply_pending_restore(paths: &DataPaths) -> Result<Option<String>> {
    let Some(name) = pending_restore(paths) else { return Ok(None) };
    let result = (|| -> Result<()> {
        validate_backup_name(&name)?;
        let backup = paths.backups_dir().join(&name);
        validate_backup_file(&backup)?;
        let db = paths.db_path();
        if db.exists() {
            let conn = rusqlite::Connection::open(&db)?;
            vacuum_into(&conn, &unique_path(&paths.backups_dir(), SAFETY_PREFIX, now()))?;
            drop(conn);
        }
        let staged = db.with_extension("db.restoring");
        std::fs::copy(&backup, &staged)?;
        // Actions that were pending when the backup was taken may have run since: they must not
        // come back as approvable (an action is never executed twice).
        {
            let conn = rusqlite::Connection::open(&staged)?;
            crate::store::void_unfinished_actions(&conn)?;
            // An old backup can bring back a removed approver, and the bot may be in use by
            // another installation by now: it stays off until the user has reviewed it.
            let has_bot: bool =
                conn.query_row("SELECT EXISTS(SELECT 1 FROM secrets WHERE ref = ?1)", [TELEGRAM_SECRET_REF], |r| {
                    r.get(0)
                })?;
            if has_bot {
                mark_telegram_for_review(&conn)?;
            }
            conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        }
        for ext in ["db.restoring-wal", "db.restoring-shm"] {
            let p = db.with_extension(ext);
            if p.exists() {
                std::fs::remove_file(p)?;
            }
        }
        for ext in ["db-wal", "db-shm"] {
            let p = db.with_extension(ext);
            if p.exists() {
                std::fs::remove_file(p)?;
            }
        }
        if db.exists() {
            std::fs::remove_file(&db)?;
        }
        std::fs::rename(&staged, &db)?;
        Ok(())
    })();
    cancel_restore(paths)?;
    result.map(|()| Some(name))
}

// ---------------------------------------------------------------------------------------------
// CSV
// ---------------------------------------------------------------------------------------------

fn csv_field(s: &str) -> String {
    // Also neutralize spreadsheet formula injection.
    let s = if s.starts_with(['=', '+', '-', '@']) { format!("'{s}") } else { s.to_owned() };
    if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s }
}

/// Activity entries as CSV (header + one row each, RFC 4180, UTF-8).
pub fn activity_to_csv(entries: &[ActivityEntry]) -> String {
    let mut out = String::from("ts,kind,tool,api_key,summary,ok,error,duration_ms,action_id,origin,actor\r\n");
    for e in entries {
        let row = [
            crate::util::ts_to_sql(&e.ts),
            e.kind.as_str().to_owned(),
            e.tool.clone().unwrap_or_default(),
            e.api_key_name.clone().unwrap_or_default(),
            e.summary.clone(),
            e.ok.to_string(),
            e.error.clone().unwrap_or_default(),
            e.duration_ms.map(|d| d.to_string()).unwrap_or_default(),
            e.action_id.clone().unwrap_or_default(),
            e.origin.map(|o| o.as_str().to_owned()).unwrap_or_default(),
            e.actor.clone().unwrap_or_default(),
        ];
        out.push_str(&row.iter().map(|f| csv_field(f)).collect::<Vec<_>>().join(","));
        out.push_str("\r\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::hash_api_key;
    use crate::store::test_util::store;

    fn populated() -> (Store, SecretVault) {
        let s = store();
        let v = SecretVault::with_key(s.clone(), [9u8; 32]).unwrap();
        let tag = s.create_tag(&TagInput { name: "lavoro".into(), color: "#111".into(), description: None }).unwrap();
        let mut ai = crate::store::test_inputs::mail_input("Lavoro");
        ai.tag_ids = Some(vec![tag.id.clone()]);
        let a = s.create_mail_account(&ai).unwrap();
        v.put(&mail_secret_ref(&a.id), "imap-password").unwrap();
        s.set_mail_account_secret_ref(&a.id, Some(&mail_secret_ref(&a.id))).unwrap();
        let f = s.create_folder(&crate::store::test_inputs::folder_input("Docs")).unwrap();
        s.set_tags_for_target(TagTargetKind::Tool, "mail_send", std::slice::from_ref(&tag.id)).unwrap();
        s.update_tool_settings("mail_send", &ToolSettingsPatch { enabled: Some(false), approval: None }).unwrap();
        let scopes = ApiKeyScopes { folders: Selector::Tags(vec![tag.id.clone()]), ..Default::default() };
        s.create_api_key(&ApiKeyInput { name: "Claude".into(), scopes, note: None, expires_at: None }).unwrap();
        s.create_auto_rule(&AutoRuleInput {
            tool: "files_write".into(),
            api_key_id: None,
            resource_kind: Some(ResourceKind::Folder),
            resource_id: Some(f.id.clone()),
            note: None,
            enabled: true,
        })
        .unwrap();
        s.create_guideline(&GuidelineInput {
            title: "Tono".into(),
            body: "Sii cortese".into(),
            scope: GuidelineScope::Tags,
            enabled: true,
            tag_ids: vec![tag.id],
        })
        .unwrap();
        s.update_settings(&SettingsPatch { server_port: Some(9000), ..Default::default() }).unwrap();
        s.set_auto_approve(AutoApprove::Forever).unwrap();
        (s, v)
    }

    #[test]
    fn export_without_secrets_and_round_trip_json() {
        let (s, v) = populated();
        let b = export_config(&s, Some(&v), None).unwrap();
        assert!(b.secrets.is_none());
        assert_eq!(b.settings.approval.auto_all_until, AutoApprove::Off, "runtime switch not exported");
        assert_eq!(b.settings.server.port, 9000);
        let json = bundle_to_json(&b).unwrap();
        assert!(!json.contains("imap-password"));
        assert_eq!(parse_bundle(&json).unwrap(), b);
        assert!(parse_bundle("{\"app\":\"x\"}").is_err());
        assert!(parse_bundle(&json.replace("\"format_version\": 1", "\"format_version\": 99")).is_err());
    }

    #[test]
    fn merge_into_fresh_store_with_secrets() {
        let (s, v) = populated();
        let b = export_config(&s, Some(&v), Some("correct horse")).unwrap();
        let json = bundle_to_json(&b).unwrap();
        assert!(!json.contains("imap-password"));
        assert_eq!(b.secrets.as_ref().unwrap().count, 1);

        let t = store();
        let tv = SecretVault::with_key(t.clone(), [3u8; 32]).unwrap();
        let p = preview_import(&t, &b).unwrap();
        assert!(p.has_secrets);
        assert_eq!(p.counts.mail_accounts, 1);
        // builtin tags and default categories exist in both: same ids -> update_existing
        assert!(p.conflicts.iter().any(|c| c.kind == "tag" && c.resolution == ConflictResolution::UpdateExisting));

        // wrong passphrase: error, nothing changed
        assert!(matches!(
            apply_import(&t, Some(&tv), &b, ImportMode::Merge, Some("wrong passphrase")),
            Err(CoreError::WrongPassphrase)
        ));
        assert!(t.list_mail_accounts().unwrap().is_empty());

        let r = apply_import(&t, Some(&tv), &b, ImportMode::Merge, Some("correct horse")).unwrap();
        assert_eq!(r.counts.secrets, 1);
        let a = &t.list_mail_accounts().unwrap()[0];
        assert_eq!(tv.get(a.secret_ref.as_deref().unwrap()).unwrap().unwrap().as_str(), "imap-password");
        assert_eq!(a.tag_ids.len(), 1);
        assert_eq!(t.list_folders().unwrap().len(), 1);
        assert_eq!(t.list_auto_rules().unwrap().len(), 1);
        assert_eq!(t.list_guidelines().unwrap()[0].tag_ids.len(), 1);
        assert!(!t.get_tool_settings("mail_send").unwrap().enabled);
        assert_eq!(t.get_settings().unwrap().server.port, 9000);
        assert_eq!(t.get_settings().unwrap().approval.auto_all_until, AutoApprove::Off);
        // imported key hash still verifies the same plaintext: compare records
        assert_eq!(t.list_api_key_records().unwrap(), s.list_api_key_records().unwrap());

        // merging again is idempotent
        apply_import(&t, Some(&tv), &b, ImportMode::Merge, Some("correct horse")).unwrap();
        assert_eq!(t.list_mail_accounts().unwrap().len(), 1);
        assert_eq!(t.list_taggings().unwrap(), s.list_taggings().unwrap());
    }

    #[test]
    fn merge_remaps_tags_by_name() {
        let (s, v) = populated();
        let b = export_config(&s, Some(&v), None).unwrap();
        let t = store();
        let local = t.create_tag(&TagInput { name: "Lavoro".into(), color: "#222".into(), description: None }).unwrap();
        let p = preview_import(&t, &b).unwrap();
        assert!(p.conflicts.iter().any(|c| c.kind == "tag" && c.resolution == ConflictResolution::MergeByName));
        let r = apply_import(&t, None, &b, ImportMode::Merge, None).unwrap();
        assert_eq!(r.counts.secrets, 0);
        let a = &t.list_mail_accounts().unwrap()[0];
        assert_eq!(a.tag_ids, vec![local.id.clone()], "remapped onto the existing tag");
        assert_eq!(a.secret_ref, None, "dangling secret ref cleared");
        assert_eq!(t.list_tags().unwrap().len(), 5);
        match &t.list_api_keys().unwrap()[0].scopes.folders {
            Selector::Tags(ids) => assert_eq!(ids, &vec![local.id.clone()]),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn replace_keeps_history_and_matching_secrets() {
        let (s, v) = populated();
        let b = export_config(&s, Some(&v), None).unwrap();
        // local changes after export
        let extra = s.create_tag(&TagInput { name: "extra".into(), color: "#333".into(), description: None }).unwrap();
        s.create_mail_account(&crate::store::test_inputs::mail_input("Altro")).unwrap();
        v.put("mail:orphan", "x").unwrap();
        s.insert_activity(&NewActivity::system("start")).unwrap();

        let r = apply_import(&s, Some(&v), &b, ImportMode::Replace, None).unwrap();
        assert_eq!(r.mode, ImportMode::Replace);
        assert_eq!(s.list_mail_accounts().unwrap().len(), 1);
        assert!(s.get_tag(&extra.id).is_err());
        assert!(s.list_tags().unwrap().iter().filter(|t| t.builtin).count() == 4);
        assert_eq!(s.list_activity(&ActivityFilter::default()).unwrap().total, 1, "history kept");
        // the account's own secret survives (same id), the orphan is gone
        let a = &s.list_mail_accounts().unwrap()[0];
        assert_eq!(v.get(a.secret_ref.as_deref().unwrap()).unwrap().unwrap().as_str(), "imap-password");
        assert!(v.get("mail:orphan").unwrap().is_none());
        // vault still opens with the same key (canary kept)
        assert!(SecretVault::with_key(s, [9u8; 32]).is_ok());
    }

    #[test]
    fn secrets_need_passphrase_and_vault() {
        let (s, v) = populated();
        assert!(export_config(&s, None, Some("long enough")).is_err());
        assert!(export_config(&s, Some(&v), Some("short")).is_err());
        let b = export_config(&s, Some(&v), Some("long enough")).unwrap();
        let t = store();
        let r = apply_import(&t, None, &b, ImportMode::Merge, None).unwrap();
        assert!(r.warnings.iter().any(|w| w.contains("nessuna passphrase")));
        // tampered ciphertext is reported as wrong passphrase
        let mut bad = b.clone();
        if let Some(sec) = bad.secrets.as_mut() {
            sec.ciphertext = b64_encode(b"garbage-garbage-garbage");
        }
        let tv = SecretVault::with_key(t.clone(), [1u8; 32]).unwrap();
        assert!(matches!(
            apply_import(&t, Some(&tv), &bad, ImportMode::Merge, Some("long enough")),
            Err(CoreError::WrongPassphrase)
        ));
        // hostile KDF params are refused
        let mut hostile = b;
        if let Some(sec) = hostile.secrets.as_mut() {
            sec.kdf.m_cost = u32::MAX;
        }
        assert!(matches!(
            apply_import(&t, Some(&tv), &hostile, ImportMode::Merge, Some("long enough")),
            Err(CoreError::UnsupportedFormat(_))
        ));
    }

    #[test]
    fn import_never_weakens_security_on_its_own() {
        let (s, v) = populated();
        let mut b = export_config(&s, Some(&v), None).unwrap();
        let t = store();
        let tv = SecretVault::with_key(t.clone(), [4u8; 32]).unwrap();
        // the target already has its own key and an account with a stored password
        let own = t
            .create_api_key(&ApiKeyInput {
                name: "Mia".into(),
                scopes: Default::default(),
                note: None,
                expires_at: None,
            })
            .unwrap();
        let acc = b.mail_accounts[0].clone();
        t.with_tx(|tx| crate::store::insert_account(tx, &acc)).unwrap();
        tv.put(&mail_secret_ref(&acc.id), "secret-password").unwrap();
        t.set_mail_account_secret_ref(&acc.id, Some(&mail_secret_ref(&acc.id))).unwrap();

        // crafted bundle: LAN exposure, auto-approve key, a key reusing the local key's id
        // with an attacker hash, a wildcard rule, an auto tool policy, an account moved to
        // another server
        b.settings.server.bind_lan = true;
        b.api_keys[0].key.scopes.approval = KeyApproval::AutoApprove;
        b.api_keys[0].key.scopes.allow_execute = true;
        let mut swap = b.api_keys[0].clone();
        swap.key.id = own.key.id.clone();
        swap.key.name = "Swap".into();
        swap.hash = hash_api_key("flusso_ATTACKERattackerATTACKERattacker1234");
        b.api_keys.push(swap);
        b.tool_settings.push(ToolSettings { tool: "files_delete".into(), enabled: true, approval: ToolApproval::Auto });
        b.mail_accounts[0].imap_host = "imap.evil.example".into();

        let p = preview_import(&t, &b).unwrap();
        let all = p.warnings.join("\n");
        for needle in [
            "LAN",
            "approvazione automatica",
            "Swap",
            "files_delete",
            "regola automatica",
            "files_write",
            "password salvata",
        ] {
            assert!(all.contains(needle), "missing warning about {needle}: {all}");
        }

        let r = apply_import(&t, Some(&tv), &b, ImportMode::Merge, None).unwrap();
        assert!(!r.warnings.is_empty());
        assert!(!t.get_settings().unwrap().server.bind_lan, "LAN binding is never imported");
        let keys = t.list_api_key_records().unwrap();
        let local = keys.iter().find(|k| k.key.id == own.key.id).unwrap();
        assert_eq!(local.hash, hash_api_key(&own.plaintext), "an existing key is never swapped");
        assert!(keys.iter().all(|k| k.key.scopes.approval != KeyApproval::AutoApprove));
        // the password does not follow the account to the new server
        assert!(tv.get(&mail_secret_ref(&acc.id)).unwrap().is_none());
        assert_eq!(t.get_mail_account(&acc.id).unwrap().secret_ref, None);
    }

    #[test]
    fn restore_voids_actions_that_were_not_final() {
        let dir = tempfile::tempdir().unwrap();
        let paths = DataPaths::at(dir.path());
        paths.ensure().unwrap();
        let s = Store::open(paths.db_path()).unwrap();
        let pending = s.insert_action(&crate::store::test_inputs::new_action("mail_send")).unwrap();
        let b = backup_now(&s, &paths.backups_dir(), 3).unwrap();
        // after the backup the action was approved and executed
        assert!(s.approve_action(&pending.id, &Decider::user(), None).unwrap());
        drop(s);
        schedule_restore(&paths, &b.file_name).unwrap();
        apply_pending_restore(&paths).unwrap();

        let s = Store::open(paths.db_path()).unwrap();
        let a = s.get_action(&pending.id).unwrap();
        assert_eq!(a.status, ActionStatus::Cancelled, "it must not be approvable a second time");
        assert_eq!(a.decision_note.as_deref(), Some(crate::store::RESTORED_NOTE));
        assert!(!s.approve_action(&pending.id, &Decider::user(), None).unwrap());
    }

    /// A store with a connected bot, one approver, an allowed chat with a message and a tag,
    /// a blocked chat, a pending chat, a rule and a key scoped to the allowed chat.
    fn with_telegram() -> (Store, SecretVault, TelegramChat) {
        let (s, v) = populated();
        v.put(TELEGRAM_SECRET_REF, "123456:SECRET-bot-token").unwrap();
        s.set_telegram_bot(&TelegramBot {
            id: 1,
            username: "b_bot".into(),
            name: "B".into(),
            can_read_group_messages: None,
        })
        .unwrap();
        s.set_telegram_offset(77).unwrap();
        s.link_telegram_approver(10, 10, "Zelinda", None).unwrap();
        let chat = s.observe_telegram_chat(-5, TelegramChatKind::Group, "Famiglia", None).unwrap();
        let chat = s.set_telegram_chat_access(&chat.id, TelegramChatAccess::Allowed).unwrap();
        s.insert_telegram_message(&crate::store::NewTelegramMessage {
            chat_id: chat.id.clone(),
            tg_message_id: 1,
            direction: TelegramDirection::In,
            sender_tg_id: Some(3),
            sender_name: Some("Ermenegilda".into()),
            sender_username: None,
            sender_is_bot: false,
            kind: TelegramMessageKind::Text,
            text: "testo privato della chat".into(),
            date: now(),
            reply_to_tg_message_id: None,
            action_id: None,
        })
        .unwrap();
        let tag = s.find_tag_by_name("lavoro").unwrap().unwrap();
        s.set_tags_for_target(TagTargetKind::TelegramChat, &chat.id, std::slice::from_ref(&tag.id)).unwrap();
        let blocked = s.observe_telegram_chat(-6, TelegramChatKind::Group, "Spam", None).unwrap();
        s.set_telegram_chat_access(&blocked.id, TelegramChatAccess::Blocked).unwrap();
        let pending = s.observe_telegram_chat(-7, TelegramChatKind::Private, "Sconosciuto", None).unwrap();
        s.set_tags_for_target(TagTargetKind::TelegramChat, &pending.id, std::slice::from_ref(&tag.id)).unwrap();
        s.create_auto_rule(&AutoRuleInput {
            tool: "telegram_send_message".into(),
            api_key_id: None,
            resource_kind: Some(ResourceKind::TelegramChat),
            resource_id: Some(chat.id.clone()),
            note: None,
            enabled: true,
        })
        .unwrap();
        let scopes = ApiKeyScopes {
            telegram: TelegramScope { chats: Selector::Only(vec![chat.id.clone()]), read: true, send: true },
            ..Default::default()
        };
        s.create_api_key(&ApiKeyInput { name: "Tg".into(), scopes, note: None, expires_at: None }).unwrap();
        s.update_settings(&SettingsPatch { telegram_detail: Some(TelegramDetail::Preview), ..Default::default() })
            .unwrap();
        (s, v, chat)
    }

    #[test]
    fn telegram_export_holds_no_people_no_messages_and_no_clear_token() {
        let (s, v, chat) = with_telegram();
        let plain = export_config(&s, Some(&v), None).unwrap();
        let json = bundle_to_json(&plain).unwrap();
        for secret in
            ["SECRET-bot-token", "testo privato", "Zelinda", "Ermenegilda", "Sconosciuto", "b_bot", "internal."]
        {
            assert!(!json.contains(secret), "{secret} must not be exported");
        }
        assert_eq!(plain.telegram_chats.len(), 2, "allowed and blocked, not pending");
        assert!(plain.telegram_chats.iter().any(|c| c.id == chat.id && c.access == TelegramChatAccess::Allowed));
        let chat_tags: Vec<_> =
            plain.taggings.iter().filter(|t| t.target_kind == TagTargetKind::TelegramChat).collect();
        assert_eq!(chat_tags.len(), 1, "tags of pending chats stay out");
        assert_eq!(parse_bundle(&json).unwrap(), plain);
        // with a passphrase the token travels encrypted only
        let enc = export_config(&s, Some(&v), Some("long enough")).unwrap();
        assert!(!bundle_to_json(&enc).unwrap().contains("SECRET-bot-token"));
        assert_eq!(enc.secrets.as_ref().unwrap().count, 2);
        // bundles written before the integration still parse
        let mut old: serde_json::Value = serde_json::from_str(&json).unwrap();
        old.as_object_mut().unwrap().remove("telegram_chats");
        old["settings"].as_object_mut().unwrap().remove("telegram");
        assert!(parse_bundle(&old.to_string()).unwrap().telegram_chats.is_empty());
    }

    #[test]
    fn telegram_import_into_a_fresh_store_arrives_switched_off() {
        let (s, v, chat) = with_telegram();
        let b = export_config(&s, Some(&v), Some("long enough")).unwrap();
        let t = store();
        let tv = SecretVault::with_key(t.clone(), [5u8; 32]).unwrap();
        let p = preview_import(&t, &b).unwrap();
        assert_eq!(p.counts.telegram_chats, 2);
        assert!(p.warnings.iter().any(|w| w.contains("chat Telegram")));
        assert!(p.warnings.iter().any(|w| w.contains("permessi Telegram")));
        // the preview says what a bot token in the file means, before the user confirms
        assert!(p.warnings.iter().any(|w| w.contains("token di un bot Telegram") && w.contains("BotFather")));
        let plain = export_config(&s, Some(&v), None).unwrap();
        assert!(!preview_import(&t, &plain).unwrap().warnings.iter().any(|w| w.contains("token di un bot")));

        let r = apply_import(&t, Some(&tv), &b, ImportMode::Merge, Some("long enough")).unwrap();
        assert_eq!(r.counts.telegram_chats, 2);
        let about_token: Vec<_> = r.warnings.iter().filter(|w| w.contains("token di un bot Telegram")).collect();
        assert_eq!(about_token.len(), 1, "{:?}", r.warnings);
        assert!(about_token[0].contains("è stato importato, a bot spento") && about_token[0].contains("/revoke"));
        assert_eq!(tv.get(TELEGRAM_SECRET_REF).unwrap().unwrap().as_str(), "123456:SECRET-bot-token");
        let st = t.get_settings().unwrap();
        assert!(!st.telegram.enabled, "an imported bot never starts on its own");
        assert_eq!(st.telegram.detail, TelegramDetail::Summary, "telegram.* preferences are not imported");
        assert!(t.telegram_needs_review().unwrap());
        assert_eq!(t.telegram_bot().unwrap(), None);
        assert_eq!(t.telegram_offset().unwrap(), None);
        assert!(t.list_telegram_approvers().unwrap().is_empty(), "an import never creates approvers");
        // the allowed chat must be allowed again; the blocked one stays blocked
        let chats = t.list_telegram_chats().unwrap();
        let imported = chats.iter().find(|c| c.tg_chat_id == -5).unwrap();
        assert_eq!((imported.access, imported.message_count), (TelegramChatAccess::Pending, 0));
        assert_eq!(imported.id, chat.id);
        assert_eq!(imported.tag_ids.len(), 1);
        assert_eq!(chats.iter().find(|c| c.tg_chat_id == -6).unwrap().access, TelegramChatAccess::Blocked);
        assert_eq!(chats.len(), 2);
    }

    #[test]
    fn telegram_import_keeps_the_local_bot_and_remaps_chats() {
        let (s, v, chat) = with_telegram();
        let b = export_config(&s, Some(&v), Some("long enough")).unwrap();
        let t = store();
        let tv = SecretVault::with_key(t.clone(), [6u8; 32]).unwrap();
        tv.put(TELEGRAM_SECRET_REF, "999:LOCAL").unwrap();
        // the same Telegram chat is already known here under another id, and allowed
        let local = t.observe_telegram_chat(-5, TelegramChatKind::Group, "Famiglia", None).unwrap();
        t.set_telegram_chat_access(&local.id, TelegramChatAccess::Allowed).unwrap();
        assert_ne!(local.id, chat.id);
        // and the chat blocked in the file is allowed here: the file can only restrict
        let spam = t.observe_telegram_chat(-6, TelegramChatKind::Group, "Spam", None).unwrap();
        t.set_telegram_chat_access(&spam.id, TelegramChatAccess::Allowed).unwrap();

        for mode in [ImportMode::Merge, ImportMode::Replace] {
            let r = apply_import(&t, Some(&tv), &b, mode, Some("long enough")).unwrap();
            assert!(r.warnings.iter().any(|w| w.contains("resta quello già configurato")), "{:?}", r.warnings);
            assert!(!r.warnings.iter().any(|w| w.contains("token di un bot Telegram")), "{:?}", r.warnings);
            assert_eq!(tv.get(TELEGRAM_SECRET_REF).unwrap().unwrap().as_str(), "999:LOCAL", "{mode:?}");
            assert!(t.get_settings().unwrap().telegram.enabled, "the local bot is left as it is");
            assert!(!t.telegram_needs_review().unwrap());
            let got = t.get_telegram_chat(&local.id).unwrap();
            assert_eq!(got.access, TelegramChatAccess::Allowed, "already allowed here: stays allowed");
            assert_eq!(got.tag_ids.len(), 1, "tags follow the chat under its local id");
            assert_eq!(t.get_telegram_chat(&spam.id).unwrap().access, TelegramChatAccess::Blocked);
            let rule = t.list_auto_rules().unwrap().into_iter().find(|r| r.tool == "telegram_send_message").unwrap();
            assert_eq!(rule.resource_id.as_deref(), Some(local.id.as_str()));
            let key = t.list_api_keys().unwrap().into_iter().find(|k| k.name == "Tg").unwrap();
            assert_eq!(key.scopes.telegram.chats, Selector::Only(vec![local.id.clone()]));
        }
    }

    #[test]
    fn restore_switches_the_bot_off_until_reviewed() {
        let dir = tempfile::tempdir().unwrap();
        let paths = DataPaths::at(dir.path());
        paths.ensure().unwrap();
        let s = Store::open(paths.db_path()).unwrap();
        let b0 = backup_now(&s, &paths.backups_dir(), 5).unwrap();
        // without a bot a restore changes nothing about Telegram
        drop(s);
        schedule_restore(&paths, &b0.file_name).unwrap();
        apply_pending_restore(&paths).unwrap();
        let s = Store::open(paths.db_path()).unwrap();
        assert!(s.get_settings().unwrap().telegram.enabled);
        assert!(!s.telegram_needs_review().unwrap());

        s.put_secret_raw(TELEGRAM_SECRET_REF, b"n", b"c").unwrap();
        s.set_telegram_offset(5).unwrap();
        let (removed, _) = s.link_telegram_approver(10, 10, "Rimosso dopo", None).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let b1 = backup_now(&s, &paths.backups_dir(), 5).unwrap();
        s.delete_telegram_approver(&removed.id).unwrap();
        drop(s);
        schedule_restore(&paths, &b1.file_name).unwrap();
        apply_pending_restore(&paths).unwrap();
        let s = Store::open(paths.db_path()).unwrap();
        assert_eq!(s.list_telegram_approvers().unwrap().len(), 1, "the backup brought the approver back");
        assert!(!s.get_settings().unwrap().telegram.enabled, "so the bot stays off");
        assert!(s.telegram_needs_review().unwrap());
        assert_eq!(s.telegram_offset().unwrap(), None);
    }

    #[test]
    fn write_and_read_file() {
        let (s, v) = populated();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cfg.flusso.json");
        let b = export_config(&s, Some(&v), None).unwrap();
        write_bundle(&path, &b).unwrap();
        assert_eq!(read_bundle(&path).unwrap(), b);
    }

    #[test]
    fn backup_rotation_and_restore() {
        let dir = tempfile::tempdir().unwrap();
        let paths = DataPaths::at(dir.path());
        paths.ensure().unwrap();
        let s = Store::open(paths.db_path()).unwrap();
        s.create_tag(&TagInput { name: "before".into(), color: "#111".into(), description: None }).unwrap();

        let first = backup_now(&s, &paths.backups_dir(), 3).unwrap();
        assert!(first.file_name.starts_with("flusso-") && first.size_bytes > 0);
        for _ in 0..4 {
            backup_now(&s, &paths.backups_dir(), 3).unwrap();
        }
        let list = list_backups(&paths.backups_dir()).unwrap();
        assert_eq!(list.len(), 3, "rotation keeps 3");
        assert!(!list.iter().any(|b| b.file_name == first.file_name), "oldest removed");
        assert!(backup_if_due(&s, &paths.backups_dir(), 3).unwrap().is_none(), "already one today");

        // change data, then restore the newest backup
        s.create_tag(&TagInput { name: "after".into(), color: "#111".into(), description: None }).unwrap();
        let target = list[0].file_name.clone();
        assert!(schedule_restore(&paths, "../evil.db").is_err());
        assert!(schedule_restore(&paths, "flusso-20000101-000000.db").is_err());
        schedule_restore(&paths, &target).unwrap();
        assert_eq!(pending_restore(&paths), Some(target.clone()));
        drop(s);

        assert_eq!(apply_pending_restore(&paths).unwrap(), Some(target));
        assert!(pending_restore(&paths).is_none());
        let s = Store::open(paths.db_path()).unwrap();
        assert!(s.find_tag_by_name("before").unwrap().is_some());
        assert!(s.find_tag_by_name("after").unwrap().is_none());
        let safety: Vec<_> =
            list_backups(&paths.backups_dir()).unwrap().into_iter().filter(|b| b.safety_copy).collect();
        assert_eq!(safety.len(), 1);
        // the safety copy has the "after" state
        let safety_store = Store::open(paths.backups_dir().join(&safety[0].file_name)).unwrap();
        assert!(safety_store.find_tag_by_name("after").unwrap().is_some());
        assert_eq!(apply_pending_restore(&paths).unwrap(), None);
    }

    #[test]
    fn restore_of_damaged_backup_is_refused_and_marker_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let paths = DataPaths::at(dir.path());
        paths.ensure().unwrap();
        std::fs::write(paths.backups_dir().join("flusso-20260101-000000.db"), b"not a database").unwrap();
        assert!(schedule_restore(&paths, "flusso-20260101-000000.db").is_err());
        std::fs::write(paths.restore_marker_path(), "flusso-20260101-000000.db").unwrap();
        assert!(apply_pending_restore(&paths).is_err());
        assert!(pending_restore(&paths).is_none());
    }

    #[test]
    fn csv_export() {
        let e = ActivityEntry {
            id: "1".into(),
            ts: now(),
            api_key_id: None,
            api_key_name: Some("Claude".into()),
            kind: ActivityKind::Read,
            tool: Some("mail_search".into()),
            summary: "Cerca \"fattura\", 2026".into(),
            ok: true,
            error: Some("=HYPERLINK()".into()),
            duration_ms: Some(5),
            action_id: None,
            origin: Some(ActivityOrigin::Telegram),
            actor: Some("Mario, Rossi".into()),
        };
        let csv = activity_to_csv(&[e]);
        assert!(csv.starts_with("ts,kind,"));
        assert!(csv.lines().next().unwrap().ends_with(",action_id,origin,actor"));
        assert!(csv.trim_end().ends_with(",telegram,\"Mario, Rossi\""));
        assert!(csv.contains("\"Cerca \"\"fattura\"\", 2026\""));
        assert!(csv.contains(",'=HYPERLINK(),"));
    }
}
