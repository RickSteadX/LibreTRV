-- Schema version 5: held items (docs/gear-plan.md, step 3). One row per filled slot of a player's
-- containers: the container's registry index (203 the bag, 224 the class inventory, ...), by which
-- the client's requests name it; the slot in it, for the gem inventory the gem slot's id
-- (class x 0x10000 + index); the item's prefab; its count; and what it holds beyond its prefab as
-- JSON, NULL for a plain item. An empty slot has no row, and entity ids are not stored. The
-- import's inventory table stays the import's.

CREATE TABLE items (
    account_id INTEGER NOT NULL REFERENCES accounts (id),
    container  INTEGER NOT NULL CHECK (container > 0),
    slot       INTEGER NOT NULL CHECK (slot >= 0),
    prefab     TEXT    NOT NULL CHECK (length(prefab) BETWEEN 1 AND 256),
    count      INTEGER NOT NULL CHECK (count >= 1),
    data_json  TEXT    CHECK (data_json IS NULL OR json_valid(data_json)),
    PRIMARY KEY (account_id, container, slot)
) STRICT;
