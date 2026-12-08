-- Schema version 45 (gaps2 gr3): a club world's text ID (`SetWorldTextId`, `/club setworldtextid`), NULL for none,
-- which no two clubs share, its case ignored.
ALTER TABLE clubs ADD COLUMN world_text_id TEXT
    CHECK (world_text_id IS NULL OR length(world_text_id) BETWEEN 1 AND 30);
CREATE UNIQUE INDEX clubs_by_world_text_id ON clubs (world_text_id COLLATE NOCASE) WHERE world_text_id IS NOT NULL;
