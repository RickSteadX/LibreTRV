-- Schema version 25: the geode hub (the build brief's 0027 for this unit, after the start and thread units' 0025
-- and 0026; the integrator renumbers). A new kind of world, 'geode_hub': the hub reached from the atlas's geode item
-- and the geode hub portals, served from a captured entry and its captured map columns, made on its first visit and
-- kept as the Shadow Tower's lobby is. SQLite cannot widen a CHECK, so the worlds table is made anew as 0024 made it,
-- every column and index the same, the kind CHECK widened with 'geode_hub'.

PRAGMA defer_foreign_keys = ON;

-- The drop takes the table's AUTOINCREMENT mark with it; it is put back below, so that a deleted world's id is
-- still never given again.
CREATE TEMP TABLE worlds_before AS SELECT * FROM worlds;
CREATE TEMP TABLE worlds_seq AS SELECT seq FROM sqlite_sequence WHERE name = 'worlds';
DROP TABLE worlds;

CREATE TABLE worlds (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    name       TEXT    NOT NULL UNIQUE CHECK (length(name) > 0),
    kind       TEXT    NOT NULL CHECK (kind IN ('hub', 'adventure', 'cornerstone', 'run', 'tower_lobby',
                                                'club', 'vault_club', 'sky_realm', 'minigame', 'geode_hub')),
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
DELETE FROM sqlite_sequence WHERE name = 'worlds';
INSERT INTO sqlite_sequence (name, seq)
    SELECT 'worlds', max(coalesce((SELECT max(id) FROM worlds), 0), coalesce((SELECT seq FROM temp.worlds_seq), 0));
DROP TABLE temp.worlds_seq;

CREATE INDEX worlds_by_tier ON worlds (tier) WHERE tier IS NOT NULL;
