-- Schema version 21: club chests (clubs step CL7). What a club's chest and its officer chest hold: one row per filled
-- slot, with the columns of chest_items (0007), keyed by the club, the chest (officer 0 the club chest, 1 the officer
-- chest) and the slot. Every Club Chest a club places shows this one storage, so it belongs to the club, not to a
-- placed object. A plain REFERENCES, no ON DELETE, as every other table: a disband keeps these rows, so a deposited
-- item is never destroyed.
CREATE TABLE club_chest_items (
    club_id   INTEGER NOT NULL REFERENCES clubs (id),
    officer   INTEGER NOT NULL CHECK (officer IN (0, 1)),
    slot      INTEGER NOT NULL CHECK (slot >= 0),
    prefab    TEXT    NOT NULL CHECK (length(prefab) BETWEEN 1 AND 256),
    count     INTEGER NOT NULL CHECK (count >= 1),
    data_json TEXT    CHECK (data_json IS NULL OR json_valid(data_json)),
    PRIMARY KEY (club_id, officer, slot)
) STRICT;
