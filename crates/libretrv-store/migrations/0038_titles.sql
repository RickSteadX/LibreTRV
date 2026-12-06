-- Schema version 38 (titles): the titles each account owns, as its titles component 0x80A lists them, and the name
-- colours it holds (the player entity's s1 f25). `worn` is where a title is worn: 0 not, 1 as the prefix, 2 as the
-- suffix, 3 both (a title of either location may be both). Times are Unix milliseconds.
CREATE TABLE titles (
    account_id INTEGER NOT NULL REFERENCES accounts (id),
    title      TEXT    NOT NULL,
    favorite   INTEGER NOT NULL DEFAULT 0 CHECK (favorite IN (0, 1)),
    seen       INTEGER NOT NULL DEFAULT 0 CHECK (seen IN (0, 1)),
    worn       INTEGER NOT NULL DEFAULT 0 CHECK (worn BETWEEN 0 AND 3),
    granted_at INTEGER NOT NULL,
    PRIMARY KEY (account_id, title)
) STRICT;

-- A name colour, `KPlayerTitleColorType` 1 to 9, held until `expires_at`. The one the player prefers is kept in its
-- profile's extra (`name_colour`).
CREATE TABLE name_colours (
    account_id INTEGER NOT NULL REFERENCES accounts (id),
    colour     INTEGER NOT NULL CHECK (colour BETWEEN 1 AND 9),
    expires_at INTEGER NOT NULL,
    PRIMARY KEY (account_id, colour)
) STRICT;
