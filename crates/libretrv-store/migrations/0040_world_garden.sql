-- Schema version 40: the planted cells of a club's world (libretrv_world::club_garden). One row per cell, its
-- entry the planted cell as JSON (seed, planting time, what it grew into, its upkeep and each player's record of
-- a plant that is not shared); the cell's block and data word are the world's edits (chunk_edits). A world's
-- garden is written whole at each save; a club's purge and a world's deletion discard it.

CREATE TABLE world_garden (
    world_id INTEGER NOT NULL REFERENCES worlds (id),
    x        INTEGER NOT NULL,
    y        INTEGER NOT NULL,
    z        INTEGER NOT NULL,
    entry    TEXT    NOT NULL CHECK (json_valid(entry)),
    PRIMARY KEY (world_id, x, y, z)
) STRICT;
