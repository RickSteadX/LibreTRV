-- Schema version 10: the item a player placed an object from, which comes back when its owner
-- breaks it. NULL for objects the server placed and for those placed before, which took no item.

ALTER TABLE placed_objects ADD COLUMN item TEXT CHECK (length(item) BETWEEN 1 AND 256);
