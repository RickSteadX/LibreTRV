-- Schema version 33: the heroes at a club's Rally of Heroes (club part F). One row per Hero Rally Point that holds a
-- hero: its prefab, when its batch was rolled and when it came (Unix ms), its stay in whole seconds (its 0x336 s1.2,
-- FACT) and the member who summoned it, none for a hero that came by itself after a stay. No ON DELETE actions, as
-- every other table: `Clubs` removes child rows itself.
CREATE TABLE club_heroes (
    club_id     INTEGER NOT NULL REFERENCES clubs (id),
    slot        INTEGER NOT NULL CHECK (slot BETWEEN 0 AND 4),
    prefab      TEXT    NOT NULL,
    rolled_at   INTEGER NOT NULL,
    summoned_at INTEGER NOT NULL,
    stay_s      INTEGER NOT NULL CHECK (stay_s >= 0),
    summoner    INTEGER REFERENCES accounts (id),
    PRIMARY KEY (club_id, slot)
) STRICT;
