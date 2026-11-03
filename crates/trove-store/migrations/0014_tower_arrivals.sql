-- Schema version 14: where a Shadow Tower kit's rooms take their players in, marked by an admin
-- (troved's `!arrival`): a cell of one of the kit's pieces in the piece's own frame, so it holds in
-- every layout that places that piece, at any turn. One row per kit; a new mark replaces the old.

CREATE TABLE tower_arrivals (
    kit       TEXT    PRIMARY KEY CHECK (length(kit) BETWEEN 1 AND 64),
    piece     TEXT    NOT NULL CHECK (length(piece) BETWEEN 1 AND 64),
    x         INTEGER NOT NULL,
    y         INTEGER NOT NULL,
    z         INTEGER NOT NULL,
    marked_at TEXT    NOT NULL
) STRICT;
