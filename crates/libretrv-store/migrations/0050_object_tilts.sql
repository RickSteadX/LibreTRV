-- Schema version 50: how a placed object hangs, the building tool's three bits: 0 on a floor, 1 on
-- the wall behind it.

ALTER TABLE placed_objects ADD COLUMN tilt INTEGER NOT NULL DEFAULT 0 CHECK (tilt BETWEEN 0 AND 7);

-- The building tool counts an object's turns from the opposite side to the server's, so an object a
-- player had placed unturned or half turned stood with its back to where they turned it.
UPDATE placed_objects SET rotation = 2 - rotation WHERE item IS NOT NULL AND rotation IN (0, 2);
