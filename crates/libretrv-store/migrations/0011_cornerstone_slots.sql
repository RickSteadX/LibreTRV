-- Schema version 11: cornerstone slots (cornerstones step 5). A player keeps up to 4 builds, one per
-- slot (FACT, the client's component 0x96), each with its own revisions; those saved before are
-- slot 0's. A slot without a name row has the client's default name.

ALTER TABLE cornerstones ADD COLUMN slot INTEGER NOT NULL DEFAULT 0 CHECK (slot BETWEEN 0 AND 3);

CREATE INDEX cornerstones_by_slot ON cornerstones (account_id, slot, revision);

CREATE TABLE cornerstone_slots (
    account_id INTEGER NOT NULL REFERENCES accounts (id),
    slot       INTEGER NOT NULL CHECK (slot BETWEEN 0 AND 3),
    name       TEXT    NOT NULL CHECK (length(name) BETWEEN 1 AND 256),
    PRIMARY KEY (account_id, slot)
) STRICT;
