-- Schema version 26: trvd's own accounts (auth.mode libre). A player registers a login name and a password on
-- trvd's login page, logs in through the game's own login window and gets a ticket trvd signs. Accounts made
-- this way take the client account id 2^52 + their local id in accounts.glyph_account_id, which no Glyph id
-- reaches; a Glyph account converted by a setup code keeps its own. The one exception to 0001's rule: these
-- tables hold an argon2id hash of each password and SHA-256 digests of tickets' tokens and of codes, never a
-- password, a token or a code itself.

-- An account's login: its name, unique without regard to case and never shown to other players, and its
-- password hash (PHC string). `approved` is 0 while a sign-up waits for an admin (auth.approval). Failed
-- password checks count up to a lock (`locked_until`) and a right one clears them.
CREATE TABLE account_logins (
    account_id    INTEGER PRIMARY KEY REFERENCES accounts (id),
    login_name    TEXT    NOT NULL UNIQUE COLLATE NOCASE CHECK (length(login_name) BETWEEN 3 AND 24),
    password_hash TEXT    NOT NULL CHECK (password_hash LIKE '$argon2id$%'),
    approved      INTEGER NOT NULL DEFAULT 1 CHECK (approved IN (0, 1)),
    failures      INTEGER NOT NULL DEFAULT 0 CHECK (failures >= 0),
    locked_until  TEXT,
    created_at    TEXT    NOT NULL,
    changed_at    TEXT    NOT NULL
) STRICT;

-- The tickets trvd issued, by the SHA-256 of their token: the account, the address the ticket was asked from
-- (the AS login must come from it), its life, its first use at the AS and its revocation.
CREATE TABLE auth_tickets (
    token_hash    BLOB    PRIMARY KEY CHECK (length(token_hash) = 32),
    account_id    INTEGER NOT NULL REFERENCES accounts (id),
    address       TEXT,
    issued_at     TEXT    NOT NULL,
    expires_at    TEXT    NOT NULL,
    first_used_at TEXT,
    revoked_at    TEXT
) STRICT, WITHOUT ROWID;

CREATE INDEX auth_tickets_by_account ON auth_tickets (account_id);

-- Codes an admin gives out, by the SHA-256 of the code: an invite lets its holders sign up, as many times as
-- uses_left says and until expires_at (NULL: no end); a setup code (one use) sets the login of the one account
-- it names, a Glyph-era account's first or a forgotten password's new one.
CREATE TABLE auth_codes (
    id         INTEGER PRIMARY KEY,
    code_hash  BLOB    NOT NULL UNIQUE CHECK (length(code_hash) = 32),
    kind       TEXT    NOT NULL CHECK (kind IN ('invite', 'setup')),
    account_id INTEGER REFERENCES accounts (id),
    uses_left  INTEGER NOT NULL CHECK (uses_left >= 0),
    uses       INTEGER NOT NULL DEFAULT 0 CHECK (uses >= 0),
    expires_at TEXT,
    created_at TEXT    NOT NULL,
    revoked_at TEXT,
    note       TEXT    CHECK (note IS NULL OR length(note) <= 200),
    CHECK ((kind = 'setup') = (account_id IS NOT NULL))
) STRICT;

-- Sign-up settings an admin switched at run time (`trvctl auth signup`), over trvd.yaml's auth keys.
CREATE TABLE auth_settings (
    name   TEXT PRIMARY KEY CHECK (name IN ('signup', 'approval')),
    value  TEXT NOT NULL,
    set_at TEXT NOT NULL
) STRICT;
