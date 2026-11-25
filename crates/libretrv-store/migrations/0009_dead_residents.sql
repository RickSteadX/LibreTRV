-- Schema version 9: the residents of an adventure world's open ground that were killed (docs/
-- worlds-plan.md step W13c, libretrv-world's spawner). A map column's residents are drawn from the
-- world's seed and the column alone, so which columns are populated, and with whom, follows from the
-- seed; what a restart would lose is only who was killed. One row per killed resident, by its home
-- block. A world's reset or regeneration discards them.

CREATE TABLE dead_residents (
    world_id  INTEGER NOT NULL REFERENCES worlds (id),
    x         INTEGER NOT NULL,
    y         INTEGER NOT NULL,
    z         INTEGER NOT NULL,
    killed_at TEXT    NOT NULL,
    PRIMARY KEY (world_id, x, y, z)
) STRICT;
