-- Schema version 12: two kinds of world for the Shadow Tower (Shadow Tower step T2): a world made for one run,
-- deleted with its rows when the run ends, and the tower's lobby, which is kept. SQLite cannot widen a CHECK, so
-- the table is made anew with the same rows; the foreign keys that name it are checked at the commit, once its
-- rows are back. Since a run's world goes, a deleted world's id is not given again.

PRAGMA defer_foreign_keys = ON;

CREATE TEMP TABLE worlds_before AS SELECT * FROM worlds;
DROP TABLE worlds;

CREATE TABLE worlds (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    name       TEXT    NOT NULL UNIQUE CHECK (length(name) > 0),
    kind       TEXT    NOT NULL CHECK (kind IN ('hub', 'adventure', 'cornerstone', 'run', 'tower_lobby')),
    seed       INTEGER,
    profile_id TEXT,
    created_at TEXT    NOT NULL,
    pvp        INTEGER NOT NULL DEFAULT 0 CHECK (pvp IN (0, 1)),
    protection INTEGER NOT NULL DEFAULT 1 CHECK (protection IN (0, 1)),
    tier       INTEGER CHECK (tier IS NULL OR tier BETWEEN 0 AND 15),
    recipe     INTEGER CHECK (recipe IS NULL OR recipe >= 1)
) STRICT;

INSERT INTO worlds (id, name, kind, seed, profile_id, created_at, pvp, protection, tier, recipe)
    SELECT id, name, kind, seed, profile_id, created_at, pvp, protection, tier, recipe FROM temp.worlds_before;
DROP TABLE temp.worlds_before;

-- One world per tier.
CREATE UNIQUE INDEX worlds_by_tier ON worlds (tier) WHERE tier IS NOT NULL;
