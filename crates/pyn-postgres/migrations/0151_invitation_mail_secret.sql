-- Hash of the invitation secret sent only to its address; redeeming with it proves the mailbox.
ALTER TABLE server_invitations ADD COLUMN mail_secret_hash text;
