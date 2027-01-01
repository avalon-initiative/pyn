-- Hash of the administrator's code of a mailed invitation; `secret_hash` then holds the mailed one, which every
-- release accepts. Null: `secret_hash` is the only code and proves no mailbox.
ALTER TABLE server_invitations ADD COLUMN shown_secret_hash text;
