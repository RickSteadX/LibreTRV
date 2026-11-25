-- Schema version 19: clubs (clubs step CL1). Two world kinds join, a club's world and a vault club's: SQLite
-- cannot widen a CHECK, so the worlds table is made anew first, as 0012 did, with every column it has now (0012's;
-- 0013 changed only its tier index), the kind CHECK widened with 'club' and 'vault_club'. Then a club, its members
-- by account with a rank 1 (Invited) to 8 (Master), each rank's permissions where the club changed them, its
-- blocklist, and its world. No ON DELETE actions, as every other table (a later rebuild of a parent would fire
-- them): `Clubs` removes child rows itself.

PRAGMA defer_foreign_keys = ON;

-- The drop takes the table's AUTOINCREMENT mark with it; it is put back below, so that a deleted run's world id
-- is still never given again.
CREATE TEMP TABLE worlds_before AS SELECT * FROM worlds;
CREATE TEMP TABLE worlds_seq AS SELECT seq FROM sqlite_sequence WHERE name = 'worlds';
DROP TABLE worlds;

CREATE TABLE worlds (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    name       TEXT    NOT NULL UNIQUE CHECK (length(name) > 0),
    kind       TEXT    NOT NULL CHECK (kind IN ('hub', 'adventure', 'cornerstone', 'run', 'tower_lobby',
                                                'club', 'vault_club')),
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

-- 0013's: a tier may hold more than one world.
CREATE INDEX worlds_by_tier ON worlds (tier) WHERE tier IS NOT NULL;

CREATE TABLE clubs (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    name         TEXT    NOT NULL CHECK (length(name) BETWEEN 1 AND 30),
    name_key     TEXT    NOT NULL,                 -- lower case: names are unique without regard to case
    kind         INTEGER NOT NULL CHECK (kind IN (0, 1)),   -- KClubType: 0 World, 1 Storage (vault)
    motd         TEXT    NOT NULL DEFAULT '',
    world_id     INTEGER NOT NULL REFERENCES worlds (id),   -- made with the club: f3 is never empty
    created_at   TEXT    NOT NULL,
    disbanded_at TEXT                              -- set by a disband; the row, its world and chests stay
) STRICT;
CREATE UNIQUE INDEX club_name ON clubs (name_key) WHERE disbanded_at IS NULL;
CREATE TABLE club_members (
    club_id    INTEGER NOT NULL REFERENCES clubs (id),
    account_id INTEGER NOT NULL REFERENCES accounts (id),
    rank       INTEGER NOT NULL CHECK (rank BETWEEN 1 AND 8),
    joined_at  TEXT    NOT NULL,
    join_chat  INTEGER NOT NULL DEFAULT 1 CHECK (join_chat IN (0, 1)),
    position   INTEGER NOT NULL DEFAULT 0,          -- the member's own order of its clubs (0x188 f3)
    is_primary INTEGER NOT NULL DEFAULT 0 CHECK (is_primary IN (0, 1)),
    PRIMARY KEY (club_id, account_id)
) STRICT;
CREATE UNIQUE INDEX club_primary ON club_members (account_id) WHERE is_primary = 1;
CREATE TABLE club_ranks (
    club_id     INTEGER NOT NULL REFERENCES clubs (id),
    rank        INTEGER NOT NULL CHECK (rank BETWEEN 0 AND 8),
    name        TEXT,                               -- a custom name, NULL for the rank's own
    permissions INTEGER,                            -- bit n = permission n, NULL for data/clubs.yaml's default
    PRIMARY KEY (club_id, rank)
) STRICT;
CREATE TABLE club_blocks (
    club_id    INTEGER NOT NULL REFERENCES clubs (id),
    account_id INTEGER NOT NULL REFERENCES accounts (id),
    PRIMARY KEY (club_id, account_id)
) STRICT;
