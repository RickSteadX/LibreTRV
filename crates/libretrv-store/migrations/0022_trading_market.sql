-- Schema version 22 (19 to 21 are the clubs'): player trading and the Marketplace
-- (target/agents/notes/trading design section 3.2).
-- `trade_log` holds every finished trade: the two accounts and what each gave the other, as JSON
-- [{prefab, count, data}]. `market_listings` holds one row per used listing slot of a seller until
-- the slot is freed (claimed, cancelled or reclaimed): the stack, its data (decay clocks included),
-- the price and currency, the fee paid, its times in Unix milliseconds, and its state. An expired
-- listing is an open row whose `ends_at` has passed, worked out and never written; `revoked` is an
-- admin's cancel, claimed back as an expired one. `owed` is what the seller claims: for a sold
-- listing the price less the cut plus the fee, for a revoked one the fee. `market_log` holds every
-- listing's events and the currency each moved for its account. Both logs are append-only, as
-- `wallet_ledger` is, and outlive a profile reset.

CREATE TABLE trade_log (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    at        TEXT    NOT NULL,
    account_a INTEGER NOT NULL REFERENCES accounts (id),
    account_b INTEGER NOT NULL REFERENCES accounts (id),
    gave_a    TEXT    NOT NULL CHECK (json_valid(gave_a)),
    gave_b    TEXT    NOT NULL CHECK (json_valid(gave_b)),
    CHECK (account_a <> account_b)
) STRICT;

CREATE INDEX trade_log_by_a ON trade_log (account_a, id);
CREATE INDEX trade_log_by_b ON trade_log (account_b, id);

CREATE TRIGGER trade_log_no_update BEFORE UPDATE ON trade_log
BEGIN
    SELECT RAISE(ABORT, 'trade_log is append-only');
END;

CREATE TRIGGER trade_log_no_delete BEFORE DELETE ON trade_log
BEGIN
    SELECT RAISE(ABORT, 'trade_log is append-only');
END;

CREATE TRIGGER trade_log_no_replace BEFORE INSERT ON trade_log
WHEN NEW.id IN (SELECT id FROM trade_log)
BEGIN
    SELECT RAISE(ABORT, 'trade_log is append-only');
END;

CREATE TABLE market_listings (
    id         TEXT    PRIMARY KEY CHECK (length(id) = 36),
    account_id INTEGER NOT NULL REFERENCES accounts (id),
    slot       INTEGER NOT NULL CHECK (slot BETWEEN 0 AND 35),
    prefab     TEXT    NOT NULL CHECK (length(prefab) BETWEEN 1 AND 256),
    count      INTEGER NOT NULL CHECK (count BETWEEN 1 AND 9999),
    data_json  TEXT    CHECK (data_json IS NULL OR json_valid(data_json)),
    currency   TEXT    NOT NULL CHECK (length(currency) BETWEEN 1 AND 256),
    price      INTEGER NOT NULL CHECK (price BETWEEN 1 AND 50000000),
    fee        INTEGER NOT NULL CHECK (fee >= 0),
    listed_at  INTEGER NOT NULL,
    ends_at    INTEGER NOT NULL,
    state      TEXT    NOT NULL CHECK (state IN ('open', 'sold', 'revoked')),
    buyer      INTEGER REFERENCES accounts (id),
    sold_at    INTEGER,
    owed       INTEGER NOT NULL DEFAULT 0 CHECK (owed >= 0),
    UNIQUE (account_id, slot)
) STRICT;

CREATE INDEX market_listings_by_item ON market_listings (state, prefab, currency);

CREATE TABLE market_log (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    at         TEXT    NOT NULL,
    listing    TEXT    NOT NULL,
    account_id INTEGER NOT NULL REFERENCES accounts (id),
    event      TEXT    NOT NULL CHECK (event IN ('listed', 'sold', 'claimed', 'cancelled', 'reclaimed', 'revoked')),
    prefab     TEXT    NOT NULL,
    count      INTEGER NOT NULL,
    flux       INTEGER NOT NULL
) STRICT;

CREATE INDEX market_log_by_listing ON market_log (listing, id);

CREATE TRIGGER market_log_no_update BEFORE UPDATE ON market_log
BEGIN
    SELECT RAISE(ABORT, 'market_log is append-only');
END;

CREATE TRIGGER market_log_no_delete BEFORE DELETE ON market_log
BEGIN
    SELECT RAISE(ABORT, 'market_log is append-only');
END;

CREATE TRIGGER market_log_no_replace BEFORE INSERT ON market_log
WHEN NEW.id IN (SELECT id FROM market_log)
BEGIN
    SELECT RAISE(ABORT, 'market_log is append-only');
END;
