-- Schema version 48: the geode cave. A new kind of world, 'geode_cave': one instance of a Geode cave (world kind 16
-- on the wire), its letter in its name (geode_cave_<x>-<n>), made when a portal finds no instance to join and deleted
-- once it ends empty. SQLite cannot widen a CHECK, so the worlds table is made anew as 0047 made it, the kind CHECK
-- widened with 'geode_cave'.

PRAGMA defer_foreign_keys = ON;

-- The drop takes the table's AUTOINCREMENT mark with it; it is put back below, so that a deleted world's id is
-- still never given again. The drop also deletes every row of the old table, and world_likes (0042) cascades on
-- that delete: its rows are kept aside and put back once the table is made anew.
CREATE TEMP TABLE worlds_before AS SELECT * FROM worlds;
CREATE TEMP TABLE worlds_seq AS SELECT seq FROM sqlite_sequence WHERE name = 'worlds';
CREATE TEMP TABLE likes_before AS SELECT * FROM world_likes;
DROP TABLE worlds;

CREATE TABLE worlds (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    name       TEXT    NOT NULL UNIQUE CHECK (length(name) > 0),
    kind       TEXT    NOT NULL CHECK (kind IN ('hub', 'adventure', 'cornerstone', 'run', 'tower_lobby',
                                                'club', 'vault_club', 'sky_realm', 'minigame', 'geode_hub',
                                                'tutorial', 'delve', 'geode_cave')),
    seed       INTEGER,
    profile_id TEXT,
    created_at TEXT    NOT NULL,
    pvp        INTEGER NOT NULL DEFAULT 0 CHECK (pvp IN (0, 1)),
    protection INTEGER NOT NULL DEFAULT 1 CHECK (protection IN (0, 1)),
    tier       INTEGER CHECK (tier IS NULL OR tier BETWEEN 0 AND 15),
    recipe     INTEGER CHECK (recipe IS NULL OR recipe >= 1),
    overflow   INTEGER NOT NULL DEFAULT 0 CHECK (overflow IN (0, 1))
) STRICT;

INSERT INTO worlds (id, name, kind, seed, profile_id, created_at, pvp, protection, tier, recipe, overflow)
    SELECT id, name, kind, seed, profile_id, created_at, pvp, protection, tier, recipe, overflow
    FROM temp.worlds_before;
DROP TABLE temp.worlds_before;
DELETE FROM sqlite_sequence WHERE name = 'worlds';
INSERT INTO sqlite_sequence (name, seq)
    SELECT 'worlds', max(coalesce((SELECT max(id) FROM worlds), 0), coalesce((SELECT seq FROM temp.worlds_seq), 0));
DROP TABLE temp.worlds_seq;
INSERT OR IGNORE INTO world_likes (account_id, world_id, liked_at)
    SELECT account_id, world_id, liked_at FROM temp.likes_before;
DROP TABLE temp.likes_before;

CREATE INDEX worlds_by_tier ON worlds (tier) WHERE tier IS NOT NULL;
