-- Schema version 20: club zones (clubs step CL6). A zone of a club's world is a hex of its zone grid, keyed as the
-- client keys it ((r & 0xFFFF) << 16 | (q & 0xFFFF), FACT FUN_14088a4a0); a row holds what the club changed of one:
-- the build mask a rank's must meet (FACT the client's own values: 0x40 basic, 0x01 standard, 0x80 expert,
-- 0x80000000 nobody) and whether casual damage reaches it. A zone without a row is open to standard ranks and
-- damageable. No ON DELETE actions, as every other table: `Clubs` removes child rows itself.
CREATE TABLE club_zones (
    club_id    INTEGER NOT NULL REFERENCES clubs (id),
    zone       INTEGER NOT NULL CHECK (zone BETWEEN 0 AND 4294967295),
    mask       INTEGER NOT NULL CHECK (mask BETWEEN 0 AND 4294967295),
    damageable INTEGER NOT NULL CHECK (damageable IN (0, 1)),
    PRIMARY KEY (club_id, zone)
) STRICT;
