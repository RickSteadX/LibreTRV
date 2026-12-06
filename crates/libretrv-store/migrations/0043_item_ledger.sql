-- Schema version 43 (operations): each account's item gains and losses, by prefab, as every
-- write of its held items nets them (`crate::ledger`). Kept for `store.item_log_days`, then pruned;
-- unlike wallet_ledger it is not append-only. Times are RFC 3339 UTC text.
CREATE TABLE item_ledger (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id INTEGER NOT NULL REFERENCES accounts (id),
    at         TEXT    NOT NULL,
    prefab     TEXT    NOT NULL,
    delta      INTEGER NOT NULL CHECK (delta <> 0),
    source     TEXT    NOT NULL CHECK (source IN ('world', 'trade', 'market', 'store', 'claim', 'restore'))
) STRICT;

CREATE INDEX item_ledger_by_account ON item_ledger (account_id, id);
CREATE INDEX item_ledger_by_at ON item_ledger (at);
