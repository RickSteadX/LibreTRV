-- Schema version 39 (renames and overflow worlds).
--
-- When each account last logged in, and whether its player chooses a new name at its next login (an admin's forced
-- rename, a reclaimed name). Accounts that exist now count as seen at this migration, so no name is reclaimed for the
-- time before it was kept.
ALTER TABLE accounts ADD COLUMN last_login TEXT;
ALTER TABLE accounts ADD COLUMN rename_due INTEGER NOT NULL DEFAULT 0 CHECK (rename_due IN (0, 1));
UPDATE accounts SET last_login = strftime('%Y-%m-%dT%H:%M:%S', 'now') || '.000000Z';

-- A world trvd made beside a full one of its kind (its players' cap): it ends once empty, trvd deletes any left at its
-- next start, and the newest world of a kind or a tier is never one.
ALTER TABLE worlds ADD COLUMN overflow INTEGER NOT NULL DEFAULT 0 CHECK (overflow IN (0, 1));
