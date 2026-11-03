-- Schema version 13: worlds that expire (troved's world.lifetime). A tier may hold more than one
-- adventure world: one past its lifetime keeps its players until they leave while a fresh one takes
-- the newcomers. The newest world of a tier is the one a visit looks at first.

DROP INDEX worlds_by_tier;
CREATE INDEX worlds_by_tier ON worlds (tier) WHERE tier IS NOT NULL;
