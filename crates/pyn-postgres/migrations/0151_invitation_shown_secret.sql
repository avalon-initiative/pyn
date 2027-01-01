-- Hash of the administrator's code of a mailed invitation; `secret_hash` then holds the mailed one, which every
-- release accepts. Null: `secret_hash` is the only code and proves no mailbox.
ALTER TABLE server_invitations ADD COLUMN shown_secret_hash text;

-- A sign-up gets its invited role before it is activated; one that lapses takes the role with it.
ALTER TABLE memberships DROP CONSTRAINT IF EXISTS memberships_user_id_fkey;
ALTER TABLE memberships ADD CONSTRAINT memberships_user_id_fkey
    FOREIGN KEY (user_id) REFERENCES users (id) ON UPDATE CASCADE ON DELETE CASCADE;
