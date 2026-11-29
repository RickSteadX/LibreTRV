-- Schema version 28: sign-up by first login. A login name and password typed in the game's own login window that
-- trvd does not know make a provisional login (`provisional_until` set): an account row, its login and a ticket,
-- nothing in the profile tables. The player then types its invite or setup code in the game's name box. A code
-- (or, in open sign-up, the name chosen) completes it and clears `provisional_until`; one left past that time is
-- deleted, which frees its name.
ALTER TABLE account_logins ADD COLUMN provisional_until TEXT;

-- A ticket asked with a wrong password while the account has a live setup code (a password reset): the argon2id
-- hash of the password typed, which becomes the account's password once that code is typed in the name box.
ALTER TABLE auth_tickets ADD COLUMN pending_password TEXT
    CHECK (pending_password IS NULL OR pending_password LIKE '$argon2id$%');
