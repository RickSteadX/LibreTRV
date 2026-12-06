-- Schema version 36 (social): each account's view of another, as its friends list shows it. A row is one side: 1 an
-- incoming friend request, 2 an outgoing one, 3 a friend, 6 an ignored player (the client's SOCIAL_ENTRY f8). A request
-- and a friendship hold a row on each side; an ignore only the ignorer's. `since` is Unix seconds.
CREATE TABLE friends (
    account_id INTEGER NOT NULL REFERENCES accounts (id),
    other_id   INTEGER NOT NULL REFERENCES accounts (id),
    state      INTEGER NOT NULL CHECK (state IN (1, 2, 3, 6)),
    since      INTEGER NOT NULL,
    PRIMARY KEY (account_id, other_id),
    CHECK (account_id <> other_id)
) STRICT;

CREATE INDEX friends_other ON friends (other_id);
