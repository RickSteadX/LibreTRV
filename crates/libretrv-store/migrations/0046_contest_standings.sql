-- Schema version 46 (gaps2 rf1): a contest board's standing kept at a period's end, and a disbanded club's world text
-- ID freed.

-- The boards that rank what stands now (Club Power Rank, a board that never resets) pay a weekly contest from their
-- standing as the first host to pay it found it after the week's end: each account that earned a tier, with its rank
-- and score (its primary club's, on a board of clubs). `lb_state`'s `contest_frozen:<board>` holds the last period end
-- kept, whose standing may hold no row.
CREATE TABLE contest_standings (
    board       INTEGER NOT NULL,
    period_ends INTEGER NOT NULL,
    account_id  INTEGER NOT NULL REFERENCES accounts (id),
    rank        INTEGER NOT NULL CHECK (rank >= 1),
    score       REAL    NOT NULL,
    PRIMARY KEY (board, period_ends, account_id)
) STRICT;

-- A disbanded club holds no world text ID: trvd clears it at the disband, so that a live club may take it.
UPDATE clubs SET world_text_id = NULL WHERE disbanded_at IS NOT NULL;
