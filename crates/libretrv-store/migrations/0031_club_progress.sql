-- Schema version 31: a club's experience and level, the record's f15, f16 and f21 (the day's experience to its
-- 11:00 UTC end, Unix ms); each member's power rank and last time online (Unix ms), the roster's f12 and f5 (f14,
-- the Clubits donated, is 0032's club_donations); and the club log, the record's f7, one row per entry by the
-- club's sequence. A disband keeps the log with the club's row; a purge deletes it.
ALTER TABLE clubs ADD COLUMN experience INTEGER NOT NULL DEFAULT 0 CHECK (experience >= 0);
ALTER TABLE clubs ADD COLUMN level INTEGER NOT NULL DEFAULT 0 CHECK (level >= 0);
ALTER TABLE clubs ADD COLUMN experience_today INTEGER NOT NULL DEFAULT 0 CHECK (experience_today >= 0);
ALTER TABLE clubs ADD COLUMN day_ends INTEGER NOT NULL DEFAULT 0;
ALTER TABLE club_members ADD COLUMN power_rank INTEGER NOT NULL DEFAULT 0;
ALTER TABLE club_members ADD COLUMN last_online INTEGER;

CREATE TABLE club_log (
    club_id INTEGER NOT NULL REFERENCES clubs (id),
    seq     INTEGER NOT NULL CHECK (seq >= 1),
    kind    INTEGER NOT NULL CHECK (kind BETWEEN 1 AND 54),   -- the client's log line type
    at_ms   INTEGER NOT NULL,                                 -- Unix ms
    actor   INTEGER NOT NULL DEFAULT 0,                       -- an account id, 0 for none
    target  INTEGER NOT NULL DEFAULT 0,
    count   INTEGER NOT NULL DEFAULT -1,
    text    TEXT    NOT NULL DEFAULT '',
    detail  INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (club_id, seq)
) STRICT;
