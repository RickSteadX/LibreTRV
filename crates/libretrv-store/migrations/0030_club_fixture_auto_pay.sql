-- Schema version 30: a club's fixture auto-pay (`SetFixtureAutoPayEnabled`, OBSERVED in the 2026-12-05 capture):
-- whether the club pays its fixtures' upkeep itself. Kept for the club record's field, which no capture has shown yet.
ALTER TABLE clubs ADD COLUMN fixture_auto_pay INTEGER NOT NULL DEFAULT 0 CHECK (fixture_auto_pay IN (0, 1));
