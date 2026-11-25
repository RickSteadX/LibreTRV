-- Schema version 16: the claims of each account's Claims window (target/agents/notes/rewards
-- design section 2.3). `seq` rises per account and is the key of the client's 0x2E8 map; `id` is
-- the claim's f1; a row names its template, or holds an ad-hoc claim's items and text as JSON.
-- `state` is the client's (0 Unclaimed, 2 Claimed, 3 Expired); `shown` 0 keeps a row out of the
-- window. Times are Unix milliseconds.

CREATE TABLE claims (
    account_id INTEGER NOT NULL REFERENCES accounts (id),
    seq        INTEGER NOT NULL CHECK (seq >= 1),
    id         TEXT    NOT NULL UNIQUE CHECK (length(id) = 36),
    template   TEXT,
    adhoc      TEXT,
    state      INTEGER NOT NULL CHECK (state IN (0, 2, 3)),
    seen       INTEGER NOT NULL CHECK (seen IN (0, 1)),
    shown      INTEGER NOT NULL CHECK (shown IN (0, 1)),
    given_at   INTEGER NOT NULL,
    expires_at INTEGER,
    PRIMARY KEY (account_id, seq)
) STRICT;
