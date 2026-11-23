-- Schema version 18: collections are earned (the owner, 2026-11-23). The removed-list goes; an owned
-- collectable is a `collections` row of its kind. At its next start troved replays the collectables of
-- rewards already paid and turns `collections_all` on for the accounts of admin.chat_accounts, then
-- deletes the marker (troved's world host, `collections`).
UPDATE profile_meta SET extra_json = json_remove(extra_json, '$.collections_removed')
 WHERE extra_json IS NOT NULL AND json_type(extra_json, '$.collections_removed') IS NOT NULL;
INSERT OR IGNORE INTO lb_state (name, value) VALUES ('migration18_collections_earned', 1);
