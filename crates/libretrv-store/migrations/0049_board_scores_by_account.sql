-- Schema version 49: an account's leaderboard scores found by its id. A join reads them, and the table's key
-- starts with the board, so each join read every account's scores.

CREATE INDEX board_scores_by_account ON board_scores (account_id);
