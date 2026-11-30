-- The verified address an account chose for the commits the server records for it; NULL keeps its email private, so
-- commits carry its private commit address.
ALTER TABLE users ADD COLUMN commit_email text;
