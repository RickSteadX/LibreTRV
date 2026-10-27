-- Schema version 7: what community chests hold (docs/gear-plan.md, step 16). One row per filled slot
-- of a placed object's own storage (its FlatInventory, component 0x16): the object, the slot, the
-- item's prefab, its count and what it holds beyond its prefab as JSON, NULL for a plain item, as the
-- items table keeps a player's. A placed object that holds items is not removed (the store refuses);
-- a world's reset or regeneration discards them with its objects.

CREATE TABLE chest_items (
    object_id INTEGER NOT NULL REFERENCES placed_objects (id),
    slot      INTEGER NOT NULL CHECK (slot >= 0),
    prefab    TEXT    NOT NULL CHECK (length(prefab) BETWEEN 1 AND 256),
    count     INTEGER NOT NULL CHECK (count >= 1),
    data_json TEXT    CHECK (data_json IS NULL OR json_valid(data_json)),
    PRIMARY KEY (object_id, slot)
) STRICT;
