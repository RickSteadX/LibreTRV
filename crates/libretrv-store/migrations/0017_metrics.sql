-- Schema version 17: each account's counters and leaderboard scores (target/agents/notes/badgeslb
-- design sections 2.1, 2.2 and 4.6). `metric` is a KPlayerMetric id; a counter at 0 has no row.
-- `board` is a leaderboards.binfab board id, `period_ends` its period's end in Unix ms (0 for a
-- board that never resets), `at` when the score last rose. `lb_state` holds server-wide values.

CREATE TABLE player_metrics (
    account_id INTEGER NOT NULL REFERENCES accounts (id),
    metric     INTEGER NOT NULL,
    value      INTEGER NOT NULL,
    PRIMARY KEY (account_id, metric)
) STRICT;
CREATE INDEX player_metrics_rank ON player_metrics (metric, value);

CREATE TABLE board_scores (
    board       INTEGER NOT NULL,
    period_ends INTEGER NOT NULL,
    account_id  INTEGER NOT NULL REFERENCES accounts (id),
    score       REAL    NOT NULL,
    at          INTEGER NOT NULL,
    PRIMARY KEY (board, period_ends, account_id)
) STRICT;
CREATE INDEX board_scores_rank ON board_scores (board, period_ends, score);

CREATE TABLE lb_state (
    name  TEXT    PRIMARY KEY,
    value INTEGER NOT NULL
) STRICT;
