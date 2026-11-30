-- An account's preferences; NULL is the default. They go with the users row when the account is deleted.
ALTER TABLE users ADD COLUMN comment_order text
    CHECK (comment_order IN ('oldest_first', 'newest_first'));
