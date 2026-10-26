-- Schema version 6: adventure worlds of a tier (docs/worlds-plan.md, step W3). A world of a tier is the one
-- adventure world of that zone level, 0 (Novice) to 15 (Uber 12), made on first need and kept until an
-- admin regenerates it (the owner's choice). It is made from the seed and from the version of the built-in
-- recipe it was made with, so the same row gives the same world after an upgrade. Other worlds hold neither.

ALTER TABLE worlds ADD COLUMN tier INTEGER CHECK (tier IS NULL OR tier BETWEEN 0 AND 15);
ALTER TABLE worlds ADD COLUMN recipe INTEGER CHECK (recipe IS NULL OR recipe >= 1);

-- One world per tier.
CREATE UNIQUE INDEX worlds_by_tier ON worlds (tier) WHERE tier IS NOT NULL;
