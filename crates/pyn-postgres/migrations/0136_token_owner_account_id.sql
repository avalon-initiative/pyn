-- The account a token's owner was when the token was made: names are reused, account ids are not.
ALTER TABLE tokens ADD COLUMN owner_account_id text;

-- An organization younger than the token took the name after it was made.
UPDATE tokens t SET owner_account_id = u.account_id FROM users u
WHERE u.id = t.owner AND (t.owner = t.user_id OR (u.kind = 'org' AND u.created_at <= t.created_at));

-- Revoked so that its creator taking the name does not turn it into a token of their own.
UPDATE tokens SET revoked_at = now()
WHERE owner <> user_id AND owner_account_id IS NULL AND revoked_at IS NULL;
