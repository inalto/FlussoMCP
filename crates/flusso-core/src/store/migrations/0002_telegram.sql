-- FlussoMCP schema v2: Telegram integration (DESIGN.md section 11.2).

-- SQLite cannot alter a CHECK constraint: `taggings` and `auto_rules` are rebuilt to accept
-- the new kind `telegram_chat`. Rows are copied as they are.
CREATE TABLE taggings_v2 (
    tag_id      TEXT NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    target_kind TEXT NOT NULL CHECK (target_kind IN ('tool', 'mail_account', 'folder', 'guideline', 'telegram_chat')),
    target_id   TEXT NOT NULL,
    PRIMARY KEY (tag_id, target_kind, target_id)
);
INSERT INTO taggings_v2(tag_id, target_kind, target_id) SELECT tag_id, target_kind, target_id FROM taggings;
DROP TABLE taggings;
ALTER TABLE taggings_v2 RENAME TO taggings;
CREATE INDEX taggings_target ON taggings(target_kind, target_id);

CREATE TABLE auto_rules_v2 (
    id            TEXT PRIMARY KEY,
    tool          TEXT NOT NULL,
    api_key_id    TEXT,
    resource_kind TEXT CHECK (resource_kind IS NULL OR resource_kind IN ('mail_account', 'folder', 'telegram_chat')),
    resource_id   TEXT,
    note          TEXT,
    enabled       INTEGER NOT NULL DEFAULT 1,
    created_at    TEXT NOT NULL,
    hits          INTEGER NOT NULL DEFAULT 0
);
INSERT INTO auto_rules_v2(id, tool, api_key_id, resource_kind, resource_id, note, enabled, created_at, hits)
    SELECT id, tool, api_key_id, resource_kind, resource_id, note, enabled, created_at, hits FROM auto_rules;
DROP TABLE auto_rules;
ALTER TABLE auto_rules_v2 RENAME TO auto_rules;
CREATE INDEX auto_rules_tool ON auto_rules(tool);

-- Who decided, by name (snapshot like api_key_name: survives the removal of the approver).
ALTER TABLE actions ADD COLUMN decided_by_name TEXT;
-- Where an activity row comes from (NULL = the app or the MCP server, 'telegram') and who did it.
ALTER TABLE activity ADD COLUMN origin TEXT;
ALTER TABLE activity ADD COLUMN actor TEXT;

CREATE TABLE telegram_approvers (
    id           TEXT PRIMARY KEY,
    tg_user_id   INTEGER NOT NULL UNIQUE,
    tg_chat_id   INTEGER NOT NULL,
    name         TEXT NOT NULL,
    username     TEXT,
    linked_at    TEXT NOT NULL,
    last_seen_at TEXT
);

CREATE TABLE telegram_chats (
    id              TEXT PRIMARY KEY,
    tg_chat_id      INTEGER NOT NULL UNIQUE,
    kind            TEXT NOT NULL CHECK (kind IN ('private', 'group', 'supergroup', 'channel')),
    title           TEXT NOT NULL,
    username        TEXT,
    access          TEXT NOT NULL DEFAULT 'pending' CHECK (access IN ('pending', 'allowed', 'blocked')),
    bot_present     INTEGER NOT NULL DEFAULT 1,
    first_seen_at   TEXT NOT NULL,
    last_seen_at    TEXT NOT NULL,
    allowed_at      TEXT,
    last_message_at TEXT
);

CREATE TABLE telegram_messages (
    id                     TEXT PRIMARY KEY,
    chat_id                TEXT NOT NULL REFERENCES telegram_chats(id) ON DELETE CASCADE,
    tg_message_id          INTEGER NOT NULL,
    direction              TEXT NOT NULL CHECK (direction IN ('in', 'out')),
    sender_tg_id           INTEGER,
    sender_name            TEXT,
    sender_username        TEXT,
    sender_is_bot          INTEGER NOT NULL DEFAULT 0,
    kind                   TEXT NOT NULL CHECK (kind IN ('text', 'media')),
    text                   TEXT NOT NULL,
    date                   TEXT NOT NULL,
    reply_to_tg_message_id INTEGER,
    action_id              TEXT,
    UNIQUE (chat_id, tg_message_id)
);
CREATE INDEX telegram_messages_chat ON telegram_messages(chat_id, date);

-- One approval message sent to one approver.
CREATE TABLE telegram_notices (
    id            TEXT PRIMARY KEY,
    approver_id   TEXT NOT NULL REFERENCES telegram_approvers(id) ON DELETE CASCADE,
    tg_chat_id    INTEGER NOT NULL,
    tg_message_id INTEGER NOT NULL,
    kind          TEXT NOT NULL CHECK (kind IN ('single', 'list')),
    detail        TEXT NOT NULL,
    language      TEXT NOT NULL,
    dirty         INTEGER NOT NULL DEFAULT 0,
    created_at    TEXT NOT NULL,
    closed_at     TEXT
);
CREATE INDEX telegram_notices_open ON telegram_notices(closed_at);

-- One action inside a message, with the nonce carried by its buttons.
CREATE TABLE telegram_notice_items (
    notice_id     TEXT NOT NULL REFERENCES telegram_notices(id) ON DELETE CASCADE,
    action_id     TEXT NOT NULL,
    position      INTEGER NOT NULL,
    nonce         TEXT NOT NULL UNIQUE,
    state         TEXT NOT NULL DEFAULT 'open' CHECK (state IN ('open', 'confirming', 'closed')),
    confirm_until TEXT,
    PRIMARY KEY (notice_id, action_id)
);
CREATE INDEX telegram_notice_items_action ON telegram_notice_items(action_id);
