-- Schema version 8: the dungeons an admin placed in an adventure world (docs/worlds-plan.md step
-- W13, `trovectl world dungeon place`). One row per hex of the world's layout (its axial q and r)
-- that holds the named kit in place of what the world's own draw puts there; the world's ground
-- reads them every time it is made. A world's regeneration discards them.

CREATE TABLE world_dungeons (
    world_id  INTEGER NOT NULL REFERENCES worlds (id),
    q         INTEGER NOT NULL,
    r         INTEGER NOT NULL,
    kit       TEXT    NOT NULL CHECK (length(kit) BETWEEN 1 AND 64),
    placed_at TEXT    NOT NULL,
    PRIMARY KEY (world_id, q, r)
) STRICT;
