-- Schema version 3: placed objects (docs/showcase.md, step W7). Decorations, crafting stations and
-- the other placeables that are entities rather than blocks, one row per object: the prefab it is
-- spawned from, the block cell it stands on (one object per cell and world), its turn about the
-- vertical axis in quarter turns, and the account that placed it (NULL when the server did).

CREATE TABLE placed_objects (
    id         INTEGER PRIMARY KEY,
    world_id   INTEGER NOT NULL REFERENCES worlds (id),
    path       TEXT    NOT NULL CHECK (length(path) BETWEEN 1 AND 256),
    x          INTEGER NOT NULL,
    y          INTEGER NOT NULL,
    z          INTEGER NOT NULL,
    rotation   INTEGER NOT NULL CHECK (rotation BETWEEN 0 AND 3),
    owner_id   INTEGER REFERENCES accounts (id),
    created_at TEXT    NOT NULL,
    UNIQUE (world_id, x, y, z)
) STRICT;
