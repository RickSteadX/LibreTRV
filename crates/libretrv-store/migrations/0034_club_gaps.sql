-- Schema version 34 (clubs wave 1, part G): a club's Club HQ opt-out (`SetAllowInClubHQ`) and its world's own name
-- (`/renameworld`, NULL for the club's name); each club account's last primary-club change, Unix seconds (the 24 h
-- primary cooldown, kept over a restart); each member's last time online seeded; and the old rank defaults pinned.
ALTER TABLE clubs ADD COLUMN hq_opt_out INTEGER NOT NULL DEFAULT 0 CHECK (hq_opt_out IN (0, 1));
ALTER TABLE clubs ADD COLUMN world_name TEXT CHECK (world_name IS NULL OR length(world_name) BETWEEN 1 AND 30);

CREATE TABLE club_accounts (
    account_id INTEGER PRIMARY KEY REFERENCES accounts (id),
    primary_at INTEGER                                 -- the last primary-club change, NULL for none
) STRICT;

-- A member not seen since migration 0031 counts as online now (club_members.last_online, Unix ms): an absent
-- President's 30 days start at this migration at the latest.
UPDATE club_members SET last_online = CAST(strftime('%s', 'now') AS INTEGER) * 1000 WHERE last_online IS NULL;

-- data/clubs.yaml's rank defaults become the official ones. A live club keeps the grid it shows now: each rank
-- that held the old default holds it as its own setting, until the club resets the rank.
WITH old (rank, bits) AS (
    VALUES (2, 33554436), (3, 167912485), (4, 167928941), (5, 176318445), (6, 179240957), (7, 246415357),
           (8, 246415357)
)
INSERT INTO club_ranks (club_id, rank, name, permissions)
    SELECT c.id, old.rank, NULL, old.bits FROM clubs c, old WHERE c.disbanded_at IS NULL
    ON CONFLICT (club_id, rank) DO UPDATE SET permissions = coalesce(club_ranks.permissions, excluded.permissions);
