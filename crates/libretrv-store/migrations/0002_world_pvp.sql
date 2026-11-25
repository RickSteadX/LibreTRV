-- Schema version 2: the per-world PvP switch (docs/showcase.md, step P7). In a PvP world every player
-- can damage every other; off by default, so existing worlds stay PvE.

ALTER TABLE worlds ADD COLUMN pvp INTEGER NOT NULL DEFAULT 0 CHECK (pvp IN (0, 1));
