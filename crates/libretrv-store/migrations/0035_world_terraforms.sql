-- Schema version 35: the zones terraformed in a club's world (libretrv_world::terraform). One row per hex of
-- the world's zone grid (its axial q and r) that a terraformer turned into the objective named, a path of the
-- terraforming data's; the world's ground and definition read them every time the world is made, in the order
-- `seq` gives, a hex's first terraform's (a hex terraformed again keeps its place). A club's purge discards them.

CREATE TABLE world_terraforms (
    world_id       INTEGER NOT NULL REFERENCES worlds (id),
    q              INTEGER NOT NULL,
    r              INTEGER NOT NULL,
    objective      TEXT    NOT NULL CHECK (length(objective) BETWEEN 1 AND 128),
    seq            INTEGER NOT NULL,
    terraformed_at TEXT    NOT NULL,
    PRIMARY KEY (world_id, q, r)
) STRICT;
