-- Schema version 32: club fixtures (clubs part E). A club's Clubit vault and the game day its Clubit Stand last paid
-- (club_vaults, a row once either changes); each fixture it owns past its starting two, or one of those once it
-- changed, by its slot of the club's `clubfixtures`: its tier, the end of the last rent period paid (Unix ms) and,
-- placed, its place (KFixtureType and index) with its blueprint's origin, turns and placer; and each member's Clubits
-- donated. One fixture of each prefab per club (WIKI), one fixture per place. Plain REFERENCES, no ON DELETE, as
-- every other table: a disband keeps these rows (the Clubits are the club's, as its chests' items), a purge deletes
-- them (`Clubs::purge`).
CREATE TABLE club_vaults (
    club_id   INTEGER PRIMARY KEY REFERENCES clubs (id),
    clubits   INTEGER NOT NULL DEFAULT 0 CHECK (clubits >= 0),
    stand_day INTEGER NOT NULL DEFAULT -1
) STRICT;

CREATE TABLE club_fixtures (
    club_id     INTEGER NOT NULL REFERENCES clubs (id),
    slot        INTEGER NOT NULL CHECK (slot >= 0),
    prefab      TEXT    NOT NULL CHECK (length(prefab) BETWEEN 1 AND 256),
    tier        INTEGER NOT NULL CHECK (tier BETWEEN 0 AND 2),
    paid_until  INTEGER NOT NULL DEFAULT 0,
    place_kind  INTEGER CHECK (place_kind BETWEEN 0 AND 4),
    place_index INTEGER CHECK (place_index >= 0),
    x           INTEGER,
    y           INTEGER,
    z           INTEGER,
    turns       INTEGER CHECK (turns BETWEEN 0 AND 3),
    placed_by   INTEGER REFERENCES accounts (id),
    PRIMARY KEY (club_id, slot),
    UNIQUE (club_id, prefab),
    CHECK ((place_kind IS NULL) = (place_index IS NULL)
        AND (place_kind IS NULL) = (x IS NULL)
        AND (place_kind IS NULL) = (turns IS NULL))
) STRICT;

CREATE UNIQUE INDEX club_fixtures_by_place ON club_fixtures (club_id, place_kind, place_index)
    WHERE place_kind IS NOT NULL;

CREATE TABLE club_donations (
    club_id    INTEGER NOT NULL REFERENCES clubs (id),
    account_id INTEGER NOT NULL REFERENCES accounts (id),
    clubits    INTEGER NOT NULL CHECK (clubits >= 0),
    PRIMARY KEY (club_id, account_id)
) STRICT;
