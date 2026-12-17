-- FlussoMCP schema v1. Ids: UUID v7 text. Dates: RFC 3339 UTC text. JSON: TEXT.

CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE tags (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL UNIQUE COLLATE NOCASE,
    color       TEXT NOT NULL,
    description TEXT,
    builtin     INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE taggings (
    tag_id      TEXT NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    target_kind TEXT NOT NULL CHECK (target_kind IN ('tool', 'mail_account', 'folder', 'guideline')),
    target_id   TEXT NOT NULL,
    PRIMARY KEY (tag_id, target_kind, target_id)
);
CREATE INDEX taggings_target ON taggings(target_kind, target_id);

CREATE TABLE mail_accounts (
    id               TEXT PRIMARY KEY,
    name             TEXT NOT NULL,
    email            TEXT NOT NULL,
    display_name     TEXT,
    username         TEXT NOT NULL,
    imap_host        TEXT NOT NULL,
    imap_port        INTEGER NOT NULL,
    imap_security    TEXT NOT NULL CHECK (imap_security IN ('tls', 'starttls', 'none')),
    smtp_host        TEXT NOT NULL,
    smtp_port        INTEGER NOT NULL,
    smtp_security    TEXT NOT NULL CHECK (smtp_security IN ('tls', 'starttls', 'none')),
    secret_ref       TEXT,
    signature        TEXT,
    can_send         INTEGER NOT NULL DEFAULT 1,
    enabled          INTEGER NOT NULL DEFAULT 1,
    last_check_at    TEXT,
    last_check_ok    INTEGER,
    last_check_error TEXT,
    created_at       TEXT NOT NULL,
    updated_at       TEXT NOT NULL
);

CREATE TABLE categories (
    id    TEXT PRIMARY KEY,
    name  TEXT NOT NULL UNIQUE COLLATE NOCASE,
    icon  TEXT NOT NULL,
    color TEXT NOT NULL,
    sort  INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE folders (
    id          TEXT PRIMARY KEY,
    category_id TEXT NOT NULL REFERENCES categories(id) ON DELETE RESTRICT,
    name        TEXT NOT NULL,
    provider    TEXT NOT NULL CHECK (provider IN ('local', 'webdav', 'gdrive')),
    config      TEXT NOT NULL,
    access      TEXT NOT NULL CHECK (access IN ('read', 'read_write')),
    enabled     INTEGER NOT NULL DEFAULT 1,
    secret_ref  TEXT,
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);
CREATE INDEX folders_category ON folders(category_id);

CREATE TABLE api_keys (
    id           TEXT PRIMARY KEY,
    name         TEXT NOT NULL,
    prefix       TEXT NOT NULL,
    hash         TEXT NOT NULL UNIQUE,
    scopes       TEXT NOT NULL,
    note         TEXT,
    expires_at   TEXT,
    last_used_at TEXT,
    revoked_at   TEXT,
    created_at   TEXT NOT NULL
);
CREATE INDEX api_keys_prefix ON api_keys(prefix);

CREATE TABLE tool_settings (
    tool     TEXT PRIMARY KEY,
    enabled  INTEGER NOT NULL DEFAULT 1,
    approval TEXT NOT NULL DEFAULT 'ask' CHECK (approval IN ('ask', 'auto', 'block'))
);

CREATE TABLE auto_rules (
    id            TEXT PRIMARY KEY,
    tool          TEXT NOT NULL,
    api_key_id    TEXT,
    resource_kind TEXT CHECK (resource_kind IS NULL OR resource_kind IN ('mail_account', 'folder')),
    resource_id   TEXT,
    note          TEXT,
    enabled       INTEGER NOT NULL DEFAULT 1,
    created_at    TEXT NOT NULL,
    hits          INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX auto_rules_tool ON auto_rules(tool);

-- History tables keep no foreign keys: they must survive deletion of keys and resources.
CREATE TABLE actions (
    id             TEXT PRIMARY KEY,
    created_at     TEXT NOT NULL,
    api_key_id     TEXT,
    api_key_name   TEXT,
    tool           TEXT NOT NULL,
    args           TEXT NOT NULL,
    original_args  TEXT,
    summary        TEXT NOT NULL,
    preview        TEXT,
    resource_kind  TEXT,
    resource_id    TEXT,
    resource_label TEXT,
    status         TEXT NOT NULL CHECK (status IN ('pending', 'approved', 'executing', 'done', 'failed',
                                                    'rejected', 'expired', 'cancelled')),
    decided_at     TEXT,
    decided_by     TEXT,
    decision_note  TEXT,
    result         TEXT,
    error          TEXT,
    executed_at    TEXT,
    expires_at     TEXT
);
CREATE INDEX actions_status ON actions(status, created_at);
CREATE INDEX actions_created ON actions(created_at);
CREATE INDEX actions_key ON actions(api_key_id);

CREATE TABLE activity (
    id           TEXT PRIMARY KEY,
    ts           TEXT NOT NULL,
    api_key_id   TEXT,
    api_key_name TEXT,
    kind         TEXT NOT NULL CHECK (kind IN ('read', 'execute', 'auth', 'system')),
    tool         TEXT,
    summary      TEXT NOT NULL,
    ok           INTEGER NOT NULL,
    error        TEXT,
    duration_ms  INTEGER,
    action_id    TEXT
);
CREATE INDEX activity_ts ON activity(ts);

CREATE TABLE guidelines (
    id         TEXT PRIMARY KEY,
    title      TEXT NOT NULL,
    body       TEXT NOT NULL,
    scope      TEXT NOT NULL CHECK (scope IN ('global', 'tags')),
    enabled    INTEGER NOT NULL DEFAULT 1,
    sort       INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE secrets (
    ref        TEXT PRIMARY KEY,
    nonce      BLOB NOT NULL,
    ciphertext BLOB NOT NULL,
    updated_at TEXT NOT NULL
);
