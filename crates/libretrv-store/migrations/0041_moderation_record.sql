-- Schema version 41 (moderation, part 2): trade blocks among the sanctions, the notes admins keep on an account,
-- the addresses accounts logged in from (for alt links, kept a limited time), and the addresses no one may connect
-- from. Times are RFC 3339 UTC text.

-- 0037's sanctions, with a fourth kind: `trade`, the account may not trade at a trading post or in the Marketplace.
CREATE TABLE sanctions_v41 (
    id         INTEGER PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES accounts (id),
    kind       TEXT    NOT NULL CHECK (kind IN ('ban', 'mute', 'kick', 'trade')),
    channel    TEXT    CHECK (channel IN ('say', 'world', 'global', 'club', 'whisper')),
    reason     TEXT    NOT NULL,
    created_at TEXT    NOT NULL,
    ends_at    TEXT,
    lifted_at  TEXT,
    CHECK (channel IS NULL OR kind = 'mute')
) STRICT;
INSERT INTO sanctions_v41 (id, account_id, kind, channel, reason, created_at, ends_at, lifted_at)
    SELECT id, account_id, kind, channel, reason, created_at, ends_at, lifted_at FROM sanctions;
DROP TABLE sanctions;
ALTER TABLE sanctions_v41 RENAME TO sanctions;
CREATE INDEX sanctions_by_account ON sanctions (account_id, kind, id);

-- A note an admin or a moderator wrote on an account; `author` names who (`uid 1000`, `account 3`).
CREATE TABLE account_notes (
    id         INTEGER PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES accounts (id),
    author     TEXT    NOT NULL,
    text       TEXT    NOT NULL,
    created_at TEXT    NOT NULL
) STRICT;

CREATE INDEX account_notes_by_account ON account_notes (account_id, id);

-- An address an account logged in from: two accounts that share one are linked. A row whose last login is older
-- than `admin.address_days` is deleted.
CREATE TABLE login_addresses (
    account_id INTEGER NOT NULL REFERENCES accounts (id),
    address    TEXT    NOT NULL,
    first_seen TEXT    NOT NULL,
    last_seen  TEXT    NOT NULL,
    logins     INTEGER NOT NULL DEFAULT 1 CHECK (logins >= 1),
    PRIMARY KEY (account_id, address)
) STRICT, WITHOUT ROWID;

CREATE INDEX login_addresses_by_address ON login_addresses (address, account_id);
CREATE INDEX login_addresses_by_age ON login_addresses (last_seen);

-- A network no connection is taken from until `ends_at` (NULL: for good) or an admin lifts it; `account_id` is set
-- when it was one of that account's addresses.
CREATE TABLE address_bans (
    id         INTEGER PRIMARY KEY,
    network    TEXT    NOT NULL,
    account_id INTEGER REFERENCES accounts (id),
    reason     TEXT    NOT NULL,
    created_at TEXT    NOT NULL,
    ends_at    TEXT,
    lifted_at  TEXT
) STRICT;
