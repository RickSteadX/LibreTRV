-- Schema version 29: club zones restricted by account. A zone of a club's world restricts by rank (its mask, 0020)
-- or by account (`by_account` 1, the client's ByAccount, KClubZoneRestrictionType 0): then only the accounts its
-- club named in `club_zone_builders` may build there (FACT the client's policy FUN_1407ce160 reads a per-account
-- record's bit 0, and an account without one is refused). A builder row may name a zone without a club_zones row,
-- which then still restricts by rank. No ON DELETE actions, as every other table: `Clubs` removes child rows itself.
ALTER TABLE club_zones ADD COLUMN by_account INTEGER NOT NULL DEFAULT 0 CHECK (by_account IN (0, 1));

CREATE TABLE club_zone_builders (
    club_id    INTEGER NOT NULL REFERENCES clubs (id),
    zone       INTEGER NOT NULL CHECK (zone BETWEEN 0 AND 4294967295),
    account_id INTEGER NOT NULL REFERENCES accounts (id),
    PRIMARY KEY (club_id, zone, account_id)
) STRICT;
