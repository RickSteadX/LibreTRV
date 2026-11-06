-- Schema version 15: the shop's money and what an account owns of the store (troved's shop).
-- `wallets` holds an account's credits (the store's TWC) and cubits (TWP), each 0 to the client's
-- int top. `wallet_ledger` holds every change of a balance, append-only as `audit_log` is, so that
-- it outlives a profile reset, whose closing rows bring an account's sum back to 0.
-- `account_entitlements` holds what the account owns beyond its profile (buy-once products,
-- Patron), counted, with an optional end.

CREATE TABLE wallets (
    account_id INTEGER PRIMARY KEY REFERENCES accounts (id),
    credits    INTEGER NOT NULL DEFAULT 0 CHECK (credits BETWEEN 0 AND 2147483647),
    cubits     INTEGER NOT NULL DEFAULT 0 CHECK (cubits BETWEEN 0 AND 2147483647)
) STRICT;

CREATE TABLE wallet_ledger (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id INTEGER NOT NULL REFERENCES accounts (id),
    at         TEXT    NOT NULL,
    currency   TEXT    NOT NULL CHECK (currency IN ('TWC', 'TWP')),
    delta      INTEGER NOT NULL CHECK (delta <> 0),
    reason     TEXT    NOT NULL CHECK (length(reason) > 0),
    product    TEXT
) STRICT;

CREATE INDEX wallet_ledger_by_account ON wallet_ledger (account_id, id);

CREATE TRIGGER wallet_ledger_no_update BEFORE UPDATE ON wallet_ledger
BEGIN
    SELECT RAISE(ABORT, 'wallet_ledger is append-only');
END;

CREATE TRIGGER wallet_ledger_no_delete BEFORE DELETE ON wallet_ledger
BEGIN
    SELECT RAISE(ABORT, 'wallet_ledger is append-only');
END;

CREATE TRIGGER wallet_ledger_no_replace BEFORE INSERT ON wallet_ledger
WHEN NEW.id IN (SELECT id FROM wallet_ledger)
BEGIN
    SELECT RAISE(ABORT, 'wallet_ledger is append-only');
END;

CREATE TABLE account_entitlements (
    account_id  INTEGER NOT NULL REFERENCES accounts (id),
    entitlement TEXT    NOT NULL CHECK (length(entitlement) BETWEEN 1 AND 128),
    count       INTEGER NOT NULL CHECK (count >= 1),
    ends_at     TEXT,
    PRIMARY KEY (account_id, entitlement)
) STRICT;
