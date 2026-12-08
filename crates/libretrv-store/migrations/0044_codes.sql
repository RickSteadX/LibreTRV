-- Schema version 44: redeem codes and referrals, built on 0026's codes. A redeem code is an admin's code that drops
-- a claim in the Claims window of each account that redeems it (`/redeem`), once an account, as many accounts as its
-- uses; `claim` holds what it gives, as trvd's JSON. An invite may name the account that invited its holders
-- (`inviter_id`): each account it signs up is that account's referral. Times are RFC 3339 UTC text.

-- 0026's codes, with a third kind and the two new columns.
CREATE TABLE auth_codes_v44 (
    id         INTEGER PRIMARY KEY,
    code_hash  BLOB    NOT NULL UNIQUE CHECK (length(code_hash) = 32),
    kind       TEXT    NOT NULL CHECK (kind IN ('invite', 'setup', 'redeem')),
    account_id INTEGER REFERENCES accounts (id),
    uses_left  INTEGER NOT NULL CHECK (uses_left >= 0),
    uses       INTEGER NOT NULL DEFAULT 0 CHECK (uses >= 0),
    expires_at TEXT,
    created_at TEXT    NOT NULL,
    revoked_at TEXT,
    note       TEXT    CHECK (note IS NULL OR length(note) <= 200),
    inviter_id INTEGER REFERENCES accounts (id),
    claim      TEXT    CHECK (claim IS NULL OR json_valid(claim)),
    CHECK ((kind = 'setup') = (account_id IS NOT NULL)),
    CHECK (inviter_id IS NULL OR kind = 'invite'),
    CHECK ((kind = 'redeem') = (claim IS NOT NULL))
) STRICT;
INSERT INTO auth_codes_v44 (id, code_hash, kind, account_id, uses_left, uses, expires_at, created_at, revoked_at, note)
    SELECT id, code_hash, kind, account_id, uses_left, uses, expires_at, created_at, revoked_at, note FROM auth_codes;
DROP TABLE auth_codes;
ALTER TABLE auth_codes_v44 RENAME TO auth_codes;

-- Each account that redeemed a redeem code, once.
CREATE TABLE code_redemptions (
    code_id     INTEGER NOT NULL REFERENCES auth_codes (id),
    account_id  INTEGER NOT NULL REFERENCES accounts (id),
    redeemed_at TEXT    NOT NULL,
    PRIMARY KEY (code_id, account_id)
) STRICT, WITHOUT ROWID;

CREATE INDEX code_redemptions_by_account ON code_redemptions (account_id);

-- An account an invite with an inviter signed up: its inviter, and when it first reached the referral's mastery
-- level (`counted_at`), from which on it counts toward the inviter's Refer-A-Friend badge.
CREATE TABLE referrals (
    account_id   INTEGER PRIMARY KEY REFERENCES accounts (id),
    inviter_id   INTEGER NOT NULL REFERENCES accounts (id),
    signed_up_at TEXT    NOT NULL,
    counted_at   TEXT,
    CHECK (inviter_id <> account_id)
) STRICT;

CREATE INDEX referrals_by_inviter ON referrals (inviter_id, counted_at);
