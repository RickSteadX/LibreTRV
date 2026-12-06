-- Schema version 42 (world likes): the club worlds each account liked at their Homeworld Heart, which its Liked
-- Worlds window lists and whose count the world shows. `liked_at` is Unix milliseconds.
CREATE TABLE world_likes (
    account_id INTEGER NOT NULL REFERENCES accounts (id),
    world_id   INTEGER NOT NULL REFERENCES worlds (id) ON DELETE CASCADE,
    liked_at   INTEGER NOT NULL,
    PRIMARY KEY (account_id, world_id)
) STRICT;

CREATE INDEX world_likes_by_world ON world_likes (world_id);
