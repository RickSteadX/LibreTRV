-- Schema version 37 (moderation): what an admin did to an account, the spam reports players
-- filed, and the server switches an admin set at run time. Times are RFC 3339 UTC text.

-- A ban, a chat mute or a kick of an account. A ban or a mute holds until `ends_at` (NULL:
-- for good) or until an admin lifts it; a kick is over when it is made (`ends_at` = `created_at`).
-- A mute's `channel` is the one kind of chat it covers (NULL: every kind).
CREATE TABLE sanctions (
    id         INTEGER PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES accounts (id),
    kind       TEXT    NOT NULL CHECK (kind IN ('ban', 'mute', 'kick')),
    channel    TEXT    CHECK (channel IN ('say', 'world', 'global', 'club', 'whisper')),
    reason     TEXT    NOT NULL,
    created_at TEXT    NOT NULL,
    ends_at    TEXT,
    lifted_at  TEXT,
    CHECK (channel IS NULL OR kind = 'mute')
) STRICT;

CREATE INDEX sanctions_by_account ON sanctions (account_id, kind, id);

-- A player's Report Spam of another, one row per reported account and session; the reported
-- line's text is not kept. An admin resolves it with an outcome.
CREATE TABLE spam_reports (
    id          INTEGER PRIMARY KEY,
    reporter_id INTEGER NOT NULL REFERENCES accounts (id),
    reported_id INTEGER NOT NULL REFERENCES accounts (id),
    created_at  TEXT    NOT NULL,
    resolved_at TEXT,
    outcome     TEXT,
    CHECK ((resolved_at IS NULL) = (outcome IS NULL))
) STRICT;

CREATE INDEX spam_reports_by_state ON spam_reports (resolved_at, id);

-- The maintenance lock and the message of the day, kept over a restart.
CREATE TABLE server_settings (
    name   TEXT PRIMARY KEY CHECK (name IN ('locked', 'motd')),
    value  TEXT NOT NULL,
    set_at TEXT NOT NULL
) STRICT;
